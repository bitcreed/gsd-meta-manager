//! Which gsd-core a project would load, and how it compares to the synced version.
//! An install is a `gsd-core/VERSION` file. Candidates follow gsd-core's resolver order
//! (`gsd-run-resolver.md`), the first wins; [`super::queue_md`] walks the same list.
//! In range is [`GSD_CORE_SYNCED_VERSION`] to [`GSD_CORE_SYNCED_TREE_VERSION`]: above warns, below
//! notes.
//! No process is spawned.

use std::cmp::Ordering;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use super::config_json::{GSD_CORE_SYNCED_TREE_VERSION, GSD_CORE_SYNCED_VERSION};

/// A longer file is [`InstalledVersion::Unrecognised`]; only one byte past the cap is read.
pub const VERSION_READ_CAP: u64 = 256;

/// Injected so no test depends on the real environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallRoots {
    pub home: Option<PathBuf>,
    pub claude_config_dir: Option<OsString>,
    pub codex_home: Option<OsString>,
}

impl InstallRoots {
    /// The only environment read of install detection.
    pub fn from_env() -> Self {
        Self {
            home: dirs::home_dir(),
            claude_config_dir: std::env::var_os("CLAUDE_CONFIG_DIR"),
            codex_home: std::env::var_os("CODEX_HOME"),
        }
    }

    /// The global Claude home: `${CLAUDE_CONFIG_DIR:-~/.claude}`.
    pub fn claude_home(&self) -> Option<PathBuf> {
        self.config_home(self.claude_config_dir.as_ref(), ".claude")
    }

    /// The global Codex home: `${CODEX_HOME:-~/.codex}`.
    pub fn codex_home_dir(&self) -> Option<PathBuf> {
        self.config_home(self.codex_home.as_ref(), ".codex")
    }

    /// A non-blank, `~`-expanded override, else `<home>/<name>`. Unlike upstream it must be
    /// absolute: node runs in another cwd, so a relative one is never what runs.
    fn config_home(&self, override_: Option<&OsString>, name: &str) -> Option<PathBuf> {
        let explicit = override_
            .filter(|v| !v.to_string_lossy().trim().is_empty())
            .map(|value| expand_tilde(value, self.home.as_deref()))
            .filter(|path| path.is_absolute());
        match explicit {
            Some(path) => Some(path),
            None => self.home.as_ref().map(|home| home.join(name)),
        }
    }
}

/// Only `~` and `~/rest` expand (not `~user`), as upstream; a literal `~` value is relative and
/// counts as unset.
fn expand_tilde(value: &OsString, home: Option<&Path>) -> PathBuf {
    if let (Some(home), Some(s)) = (home, value.to_str()) {
        if s == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = s.strip_prefix("~/") {
            return home.join(rest);
        }
    }
    PathBuf::from(value)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallRuntime {
    /// `<root>/gsd-core`: the project root itself is the install target.
    ProjectRoot,
    /// A `.claude` (or `CLAUDE_CONFIG_DIR`) install.
    Claude,
    /// A `.codex` (or `CODEX_HOME`) install.
    Codex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallScope {
    ProjectLocal,
    Global,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallCandidate {
    /// Holds `VERSION` and `bin/`.
    pub gsd_core_dir: PathBuf,
    pub runtime: InstallRuntime,
    pub scope: InstallScope,
}

/// In resolver order (see the module doc). Without a project root only the global candidates;
/// without home or overrides only the local ones.
pub fn install_candidates(
    project_root: Option<&Path>,
    roots: &InstallRoots,
) -> Vec<InstallCandidate> {
    fn candidate(dir: PathBuf, runtime: InstallRuntime, scope: InstallScope) -> InstallCandidate {
        InstallCandidate {
            gsd_core_dir: dir.join("gsd-core"),
            runtime,
            scope,
        }
    }
    let mut out = Vec::with_capacity(5);
    if let Some(root) = project_root {
        use InstallRuntime::*;
        out.push(candidate(
            root.to_path_buf(),
            ProjectRoot,
            InstallScope::ProjectLocal,
        ));
        out.push(candidate(
            root.join(".claude"),
            Claude,
            InstallScope::ProjectLocal,
        ));
        out.push(candidate(
            root.join(".codex"),
            Codex,
            InstallScope::ProjectLocal,
        ));
    }
    if let Some(home) = roots.claude_home() {
        out.push(candidate(
            home,
            InstallRuntime::Claude,
            InstallScope::Global,
        ));
    }
    if let Some(home) = roots.codex_home_dir() {
        out.push(candidate(home, InstallRuntime::Codex, InstallScope::Global));
    }
    out
}

/// `pre` is safe to display: [`GsdVersion::parse`] accepts only `[0-9A-Za-z-]` identifiers. Build
/// metadata is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GsdVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl GsdVersion {
    /// Parse `MAJOR.MINOR.PATCH[-pre][+build]`, trimmed, with an optional
    /// leading `v`. Anything else is `None`.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s.strip_prefix('v').unwrap_or(s);
        let s = match s.split_once('+') {
            Some((rest, build)) => {
                if !valid_identifiers(build) {
                    return None;
                }
                rest
            }
            None => s,
        };
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) => {
                if !valid_identifiers(pre) {
                    return None;
                }
                (core, Some(pre.to_string()))
            }
            None => (s, None),
        };
        let mut parts = core.split('.');
        let mut number = || -> Option<u64> {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            part.parse().ok()
        };
        let (major, minor, patch) = (number()?, number()?, number()?);
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    /// Semver precedence; build metadata is ignored.
    pub fn precedence_cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

/// Non-empty dot-separated identifiers of `[0-9A-Za-z-]` only.
fn valid_identifiers(s: &str) -> bool {
    s.split('.')
        .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

/// `rc.2` sorts before `rc.10`.
pub(crate) fn compare_prerelease(a: &str, b: &str) -> Ordering {
    fn numeric(id: &str) -> bool {
        id.bytes().all(|b| b.is_ascii_digit())
    }
    let (mut left, mut right) = (a.split('.'), b.split('.'));
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (numeric(x), numeric(y)) {
                    (true, true) => {
                        // By value without overflow: fewer significant digits
                        // is smaller, then digit-wise.
                        let (x, y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                        x.len().cmp(&y.len()).then_with(|| x.cmp(y))
                    }
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

impl fmt::Display for GsdVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRelation {
    /// Above the synced tree's version.
    Newer,
    /// Between the oracle pin and the synced tree's version, inclusive.
    InRange,
    /// Below the oracle pin.
    Older,
}

pub fn relation_between(v: &GsdVersion, floor: &GsdVersion, ceiling: &GsdVersion) -> SyncRelation {
    if v.precedence_cmp(ceiling) == Ordering::Greater {
        SyncRelation::Newer
    } else if v.precedence_cmp(floor) == Ordering::Less {
        SyncRelation::Older
    } else {
        SyncRelation::InRange
    }
}

fn synced_floor() -> GsdVersion {
    GsdVersion::parse(GSD_CORE_SYNCED_VERSION)
        .expect("GSD_CORE_SYNCED_VERSION parses — pinned by the_gsd_core_sync_baseline_is_recorded")
}

fn synced_ceiling() -> GsdVersion {
    GsdVersion::parse(GSD_CORE_SYNCED_TREE_VERSION).expect(
        "GSD_CORE_SYNCED_TREE_VERSION parses — pinned by the_gsd_core_sync_baseline_is_recorded",
    )
}

pub fn relation_to_synced(v: &GsdVersion) -> SyncRelation {
    relation_between(v, &synced_floor(), &synced_ceiling())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstalledVersion {
    Parsed(GsdVersion),
    /// Present but not a version; its content is never displayed.
    Unrecognised,
}

/// `None` unless a regular file, checked first so a FIFO or device is never opened; reads at most
/// [`VERSION_READ_CAP`] + 1 bytes.
fn read_version_file(path: &Path) -> Option<InstalledVersion> {
    use std::io::Read;
    if !path.is_file() {
        return None;
    }
    let mut buf = Vec::new();
    let read = std::fs::File::open(path)
        .and_then(|file| file.take(VERSION_READ_CAP + 1).read_to_end(&mut buf));
    if read.is_err() || buf.len() as u64 > VERSION_READ_CAP {
        return Some(InstalledVersion::Unrecognised);
    }
    Some(
        std::str::from_utf8(&buf)
            .ok()
            .and_then(GsdVersion::parse)
            .map_or(InstalledVersion::Unrecognised, InstalledVersion::Parsed),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedInstall {
    pub runtime: InstallRuntime,
    pub scope: InstallScope,
    /// Logged, never drawn.
    pub gsd_core_dir: PathBuf,
    pub version: InstalledVersion,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GsdInstallStatus {
    /// No candidate holds a `VERSION` file.
    #[default]
    NotFound,
    /// The first candidate holding a `VERSION` file.
    Found(DetectedInstall),
}

/// A garbage `VERSION` still wins: falling through would misreport which install GSD loads.
pub fn detect_gsd_install(project_root: Option<&Path>, roots: &InstallRoots) -> GsdInstallStatus {
    install_candidates(project_root, roots)
        .into_iter()
        .find_map(|c| {
            read_version_file(&c.gsd_core_dir.join("VERSION")).map(|version| DetectedInstall {
                runtime: c.runtime,
                scope: c.scope,
                gsd_core_dir: c.gsd_core_dir,
                version,
            })
        })
        .map_or(GsdInstallStatus::NotFound, GsdInstallStatus::Found)
}

impl DetectedInstall {
    /// Built from the enums only, never from the path.
    pub fn source_label(&self) -> &'static str {
        match (self.scope, self.runtime) {
            (InstallScope::ProjectLocal, InstallRuntime::ProjectRoot) => "project-local (root)",
            (InstallScope::ProjectLocal, InstallRuntime::Claude) => "project-local Claude",
            (InstallScope::ProjectLocal, InstallRuntime::Codex) => "project-local Codex",
            (InstallScope::Global, InstallRuntime::ProjectRoot) => "global (root)",
            (InstallScope::Global, InstallRuntime::Claude) => "global Claude",
            (InstallScope::Global, InstallRuntime::Codex) => "global Codex",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Info,
    Warning,
}

/// Built from enum words, a validated [`GsdVersion`] and constants, so no unparsed `VERSION` byte
/// reaches it.
pub fn install_label(status: &GsdInstallStatus) -> (String, Severity) {
    let GsdInstallStatus::Found(install) = status else {
        return (
            format!("GSD not found · app synced to {GSD_CORE_SYNCED_TREE_VERSION}"),
            Severity::Info,
        );
    };
    let source = install.source_label();
    let InstalledVersion::Parsed(v) = &install.version else {
        return (
            format!("GSD (unrecognised VERSION) · {source}"),
            Severity::Info,
        );
    };
    match relation_to_synced(v) {
        SyncRelation::InRange => (format!("GSD {v} · {source}"), Severity::Ok),
        SyncRelation::Newer => (
            format!("GSD {v} · {source} · newer than synced {GSD_CORE_SYNCED_TREE_VERSION}"),
            Severity::Warning,
        ),
        SyncRelation::Older => (
            format!("GSD {v} · {source} · older than {GSD_CORE_SYNCED_VERSION}"),
            Severity::Info,
        ),
    }
}

/// The startup line: the global install against the synced version, plus counts of project-local
/// installs.
pub fn startup_summary<'a>(
    global: &GsdInstallStatus,
    projects: impl IntoIterator<Item = &'a GsdInstallStatus>,
) -> String {
    let tree = GSD_CORE_SYNCED_TREE_VERSION;
    let mut text = match global {
        GsdInstallStatus::NotFound => {
            format!("No global GSD install found · app synced to gsd-core {tree}")
        }
        GsdInstallStatus::Found(install) => {
            let source = install.source_label();
            match &install.version {
                InstalledVersion::Unrecognised => format!(
                    "GSD ({source}) has an unrecognised VERSION · app synced to gsd-core {tree}"
                ),
                InstalledVersion::Parsed(v) => match relation_to_synced(v) {
                    SyncRelation::InRange => {
                        format!("GSD {v} ({source}) · app synced to gsd-core {tree}")
                    }
                    SyncRelation::Newer => format!(
                        "GSD {v} ({source}) is newer than synced gsd-core {tree} — \
                         some formats may be unrecognised"
                    ),
                    SyncRelation::Older => format!(
                        "GSD {v} ({source}) is older than this app's \
                         {GSD_CORE_SYNCED_VERSION} baseline"
                    ),
                },
            }
        }
    };

    let (mut local, mut local_newer) = (0usize, 0usize);
    for status in projects {
        if let GsdInstallStatus::Found(install) = status {
            if install.scope == InstallScope::ProjectLocal {
                local += 1;
                if install_relation(install) == Some(SyncRelation::Newer) {
                    local_newer += 1;
                }
            }
        }
    }
    if local > 0 {
        let noun = if local == 1 {
            "project uses"
        } else {
            "projects use"
        };
        text.push_str(&format!(" · {local} {noun} a project-local GSD"));
        if local_newer > 0 {
            text.push_str(&format!(" ({local_newer} newer)"));
        }
    }
    text
}

fn install_relation(install: &DetectedInstall) -> Option<SyncRelation> {
    match &install.version {
        InstalledVersion::Parsed(v) => Some(relation_to_synced(v)),
        InstalledVersion::Unrecognised => None,
    }
}

/// In memory, no I/O: feeds the dashboard's border indicator.
pub fn newest_newer_than_synced<'a>(
    statuses: impl IntoIterator<Item = &'a GsdInstallStatus>,
) -> Option<GsdVersion> {
    statuses
        .into_iter()
        .filter_map(|status| match status {
            GsdInstallStatus::Found(DetectedInstall {
                version: InstalledVersion::Parsed(v),
                ..
            }) if relation_to_synced(v) == SyncRelation::Newer => Some(v),
            _ => None,
        })
        .max_by(|a, b| a.precedence_cmp(b))
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn floor() -> GsdVersion {
        GsdVersion::parse(GSD_CORE_SYNCED_VERSION).expect("floor parses")
    }

    fn ceiling() -> GsdVersion {
        GsdVersion::parse(GSD_CORE_SYNCED_TREE_VERSION).expect("ceiling parses")
    }

    /// Derived from the constant so a sync cannot silently flip the fixture.
    fn newer_str() -> String {
        format!("{}.0.0", ceiling().major + 1)
    }

    const OLDER: &str = "0.1.0";

    fn v(s: &str) -> GsdVersion {
        GsdVersion::parse(s).unwrap_or_else(|| panic!("{s:?} should parse"))
    }

    fn roots(home: &Path) -> InstallRoots {
        InstallRoots {
            home: Some(home.to_path_buf()),
            ..Default::default()
        }
    }

    fn write_version(base: &Path, rel: &str, content: &[u8]) {
        let dir = base.join(rel);
        fs::create_dir_all(&dir).expect("mkdir");
        fs::write(dir.join("VERSION"), content).expect("write VERSION");
    }

    fn found(status: &GsdInstallStatus) -> &DetectedInstall {
        match status {
            GsdInstallStatus::Found(d) => d,
            GsdInstallStatus::NotFound => panic!("expected an install, got NotFound"),
        }
    }

    fn layout(c: &[InstallCandidate]) -> Vec<(PathBuf, InstallRuntime, InstallScope)> {
        c.iter()
            .map(|c| (c.gsd_core_dir.clone(), c.runtime, c.scope))
            .collect()
    }

    #[test]
    fn install_candidates_follow_the_resolver_order() {
        let root = Path::new("/p");
        let home = Path::new("/h");
        use InstallRuntime::*;
        use InstallScope::*;
        assert_eq!(
            layout(&install_candidates(Some(root), &roots(home))),
            vec![
                (PathBuf::from("/p/gsd-core"), ProjectRoot, ProjectLocal),
                (PathBuf::from("/p/.claude/gsd-core"), Claude, ProjectLocal),
                (PathBuf::from("/p/.codex/gsd-core"), Codex, ProjectLocal),
                (PathBuf::from("/h/.claude/gsd-core"), Claude, Global),
                (PathBuf::from("/h/.codex/gsd-core"), Codex, Global),
            ]
        );
    }

    #[test]
    fn install_candidates_without_a_project_are_only_global() {
        let got = install_candidates(None, &roots(Path::new("/h")));
        assert_eq!(
            layout(&got),
            vec![
                (
                    PathBuf::from("/h/.claude/gsd-core"),
                    InstallRuntime::Claude,
                    InstallScope::Global
                ),
                (
                    PathBuf::from("/h/.codex/gsd-core"),
                    InstallRuntime::Codex,
                    InstallScope::Global
                ),
            ]
        );
    }

    #[test]
    fn install_candidates_without_a_home_are_only_project_local() {
        let got = install_candidates(Some(Path::new("/p")), &InstallRoots::default());
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|c| c.scope == InstallScope::ProjectLocal));
    }

    #[test]
    fn a_non_blank_override_replaces_the_home_default() {
        let r = InstallRoots {
            home: Some(PathBuf::from("/h")),
            claude_config_dir: Some(OsString::from("/cc")),
            codex_home: Some(OsString::from("/cx")),
        };
        let got = install_candidates(None, &r);
        assert_eq!(
            got.iter()
                .map(|c| c.gsd_core_dir.clone())
                .collect::<Vec<_>>(),
            vec![PathBuf::from("/cc/gsd-core"), PathBuf::from("/cx/gsd-core")],
            "an override REPLACES the home default, it does not add a candidate"
        );
        // Without a home, an override still yields its global candidate.
        let no_home = InstallRoots { home: None, ..r };
        assert_eq!(install_candidates(None, &no_home).len(), 2);
    }

    #[test]
    fn a_blank_override_falls_back_to_the_home_default() {
        for blank in ["", "   ", "\t"] {
            let r = InstallRoots {
                home: Some(PathBuf::from("/h")),
                claude_config_dir: Some(OsString::from(blank)),
                codex_home: Some(OsString::from(blank)),
            };
            assert_eq!(
                install_candidates(None, &r)
                    .iter()
                    .map(|c| c.gsd_core_dir.clone())
                    .collect::<Vec<_>>(),
                vec![
                    PathBuf::from("/h/.claude/gsd-core"),
                    PathBuf::from("/h/.codex/gsd-core"),
                ],
                "override {blank:?} is blank and must fall back"
            );
        }
    }

    #[test]
    fn a_tilde_override_expands_against_home() {
        let r = InstallRoots {
            home: Some(PathBuf::from("/h")),
            claude_config_dir: Some(OsString::from("~/x")),
            codex_home: Some(OsString::from("~")),
        };
        assert_eq!(
            install_candidates(None, &r)
                .iter()
                .map(|c| c.gsd_core_dir.clone())
                .collect::<Vec<_>>(),
            vec![PathBuf::from("/h/x/gsd-core"), PathBuf::from("/h/gsd-core")]
        );
    }

    #[test]
    fn a_relative_override_falls_back_to_the_home_default() {
        for relative in ["rel/cc", "~user/cc"] {
            let r = InstallRoots {
                home: Some(PathBuf::from("/h")),
                claude_config_dir: Some(OsString::from(relative)),
                codex_home: Some(OsString::from(relative.replace("cc", "cx"))),
            };
            assert_eq!(
                install_candidates(None, &r)
                    .iter()
                    .map(|c| c.gsd_core_dir.clone())
                    .collect::<Vec<_>>(),
                vec![
                    PathBuf::from("/h/.claude/gsd-core"),
                    PathBuf::from("/h/.codex/gsd-core"),
                ],
                "override {relative:?} is relative and must count as unset"
            );
        }
        // Without a home `~` stays relative, so there is no global candidate.
        let no_home = InstallRoots {
            home: None,
            claude_config_dir: Some(OsString::from("~/x")),
            codex_home: None,
        };
        assert!(install_candidates(None, &no_home).is_empty());
    }

    #[test]
    fn a_project_local_install_overrides_a_global_one() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        write_version(root.path(), ".claude/gsd-core", OLDER.as_bytes());
        write_version(home.path(), ".claude/gsd-core", newer_str().as_bytes());

        let status = detect_gsd_install(Some(root.path()), &roots(home.path()));
        let d = found(&status);
        assert_eq!(d.scope, InstallScope::ProjectLocal);
        assert_eq!(d.runtime, InstallRuntime::Claude);
        assert_eq!(d.gsd_core_dir, root.path().join(".claude/gsd-core"));
        assert_eq!(d.version, InstalledVersion::Parsed(v(OLDER)));
    }

    #[test]
    fn a_codex_only_home_is_a_global_codex_install() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        write_version(
            home.path(),
            ".codex/gsd-core",
            GSD_CORE_SYNCED_VERSION.as_bytes(),
        );
        let status = detect_gsd_install(Some(root.path()), &roots(home.path()));
        let d = found(&status);
        assert_eq!(
            (d.runtime, d.scope),
            (InstallRuntime::Codex, InstallScope::Global)
        );
    }

    #[test]
    fn claude_beats_codex_at_global_scope() {
        let home = TempDir::new().unwrap();
        write_version(
            home.path(),
            ".claude/gsd-core",
            GSD_CORE_SYNCED_VERSION.as_bytes(),
        );
        write_version(
            home.path(),
            ".codex/gsd-core",
            GSD_CORE_SYNCED_TREE_VERSION.as_bytes(),
        );
        let status = detect_gsd_install(None, &roots(home.path()));
        let d = found(&status);
        assert_eq!(
            (d.runtime, d.scope),
            (InstallRuntime::Claude, InstallScope::Global)
        );
        assert_eq!(d.version, InstalledVersion::Parsed(floor()));
    }

    #[test]
    fn a_project_local_codex_beats_a_global_claude() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        write_version(
            root.path(),
            ".codex/gsd-core",
            GSD_CORE_SYNCED_TREE_VERSION.as_bytes(),
        );
        write_version(
            home.path(),
            ".claude/gsd-core",
            GSD_CORE_SYNCED_VERSION.as_bytes(),
        );
        let status = detect_gsd_install(Some(root.path()), &roots(home.path()));
        let d = found(&status);
        assert_eq!(
            (d.runtime, d.scope),
            (InstallRuntime::Codex, InstallScope::ProjectLocal)
        );
    }

    #[test]
    fn no_version_anywhere_is_not_found() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        // A gsd-core checkout carries `gsd-core/` but no VERSION.
        fs::create_dir_all(root.path().join("gsd-core/bin")).unwrap();
        assert_eq!(
            detect_gsd_install(Some(root.path()), &roots(home.path())),
            GsdInstallStatus::NotFound
        );
    }

    #[test]
    fn a_version_directory_is_skipped() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        fs::create_dir_all(root.path().join(".claude/gsd-core/VERSION")).unwrap();
        write_version(
            home.path(),
            ".codex/gsd-core",
            GSD_CORE_SYNCED_VERSION.as_bytes(),
        );
        let status = detect_gsd_install(Some(root.path()), &roots(home.path()));
        let d = found(&status);
        assert_eq!(
            (d.runtime, d.scope),
            (InstallRuntime::Codex, InstallScope::Global)
        );
    }

    #[test]
    fn a_garbage_local_version_is_unrecognised_and_does_not_fall_through() {
        let root = TempDir::new().unwrap();
        let home = TempDir::new().unwrap();
        write_version(root.path(), ".claude/gsd-core", b"banana");
        write_version(
            home.path(),
            ".claude/gsd-core",
            GSD_CORE_SYNCED_VERSION.as_bytes(),
        );
        let status = detect_gsd_install(Some(root.path()), &roots(home.path()));
        let d = found(&status);
        assert_eq!(d.scope, InstallScope::ProjectLocal);
        assert_eq!(d.version, InstalledVersion::Unrecognised);
    }

    #[test]
    fn an_oversized_or_non_utf8_version_is_unrecognised() {
        let home = TempDir::new().unwrap();
        let mut big = GSD_CORE_SYNCED_VERSION.as_bytes().to_vec();
        big.resize(VERSION_READ_CAP as usize + 1, b' ');
        write_version(home.path(), ".claude/gsd-core", &big);
        let status = detect_gsd_install(None, &roots(home.path()));
        assert_eq!(found(&status).version, InstalledVersion::Unrecognised);

        // Exactly at the cap still parses (trailing whitespace is trimmed).
        big.truncate(VERSION_READ_CAP as usize);
        write_version(home.path(), ".claude/gsd-core", &big);
        let status = detect_gsd_install(None, &roots(home.path()));
        assert_eq!(found(&status).version, InstalledVersion::Parsed(floor()));

        write_version(home.path(), ".claude/gsd-core", b"1.14.0\xff");
        let status = detect_gsd_install(None, &roots(home.path()));
        assert_eq!(found(&status).version, InstalledVersion::Unrecognised);
    }

    #[test]
    fn version_parse_accepts_semver_forms() {
        assert_eq!(
            v("1.14.0"),
            GsdVersion {
                major: 1,
                minor: 14,
                patch: 0,
                pre: None
            }
        );
        assert_eq!(v("1.14.0\n"), v("1.14.0"));
        assert_eq!(v(" v1.15.0 "), v("1.15.0"));
        assert_eq!(v("1.16.0-rc.1").pre.as_deref(), Some("rc.1"));
        assert_eq!(
            v("1.15.0+build.5"),
            v("1.15.0"),
            "build metadata is dropped"
        );
        assert_eq!(v("1.16.0-rc.1").to_string(), "1.16.0-rc.1");
    }

    #[test]
    fn version_parse_rejects_everything_else() {
        for bad in [
            "",
            "banana",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3-",
            "1.2.3-rc..1",
            "1.2.3+",
            "1.2.3-r\u{1b}c",
            "\u{1b}[31m1.2.3",
            "1.2.3 4",
        ] {
            assert_eq!(GsdVersion::parse(bad), None, "{bad:?} must not parse");
        }
    }

    #[test]
    fn relation_between_the_floor_and_the_ceiling() {
        let (f, c) = (v("1.14.0"), v("1.15.0"));
        for s in ["1.16.0", "1.15.1", "2.0.0"] {
            assert_eq!(relation_between(&v(s), &f, &c), SyncRelation::Newer, "{s}");
        }
        for s in ["1.15.0", "1.14.0", "1.14.5", "1.15.0-rc.1"] {
            assert_eq!(
                relation_between(&v(s), &f, &c),
                SyncRelation::InRange,
                "{s}"
            );
        }
        for s in ["1.13.9", "1.14.0-rc.1"] {
            assert_eq!(relation_between(&v(s), &f, &c), SyncRelation::Older, "{s}");
        }
    }

    #[test]
    fn prerelease_identifiers_follow_semver_precedence() {
        use Ordering::*;
        let cmp = |a: &str, b: &str| v(a).precedence_cmp(&v(b));
        assert_eq!(
            cmp("1.0.0-rc.2", "1.0.0-rc.10"),
            Less,
            "numeric ids compare by value"
        );
        assert_eq!(
            cmp("1.0.0-1", "1.0.0-alpha"),
            Less,
            "numeric < alphanumeric"
        );
        assert_eq!(cmp("1.0.0-alpha", "1.0.0-beta"), Less);
        assert_eq!(
            cmp("1.0.0-alpha", "1.0.0-alpha.1"),
            Less,
            "a shorter prefix sorts lower"
        );
        assert_eq!(
            cmp("1.0.0-rc.1", "1.0.0"),
            Less,
            "a release beats its prereleases"
        );
        assert_eq!(cmp("1.0.0", "1.0.0"), Equal);
        assert_eq!(
            cmp("1.0.0+a", "1.0.0+b"),
            Equal,
            "build metadata is ignored"
        );
        assert_eq!(cmp("2.0.0", "1.99.99"), Greater);
    }

    #[test]
    fn relation_to_synced_uses_the_constants() {
        assert_eq!(relation_to_synced(&ceiling()), SyncRelation::InRange);
        assert_eq!(relation_to_synced(&floor()), SyncRelation::InRange);
        assert_eq!(relation_to_synced(&v(&newer_str())), SyncRelation::Newer);
        assert_eq!(relation_to_synced(&v(OLDER)), SyncRelation::Older);
    }

    fn install(
        runtime: InstallRuntime,
        scope: InstallScope,
        version: InstalledVersion,
    ) -> GsdInstallStatus {
        GsdInstallStatus::Found(DetectedInstall {
            runtime,
            scope,
            gsd_core_dir: PathBuf::from("/secret/path/gsd-core"),
            version,
        })
    }

    #[test]
    fn install_label_names_version_source_and_relation() {
        use InstallRuntime::*;
        use InstallScope::*;
        let newer = newer_str();
        let cases = [
            (
                install(Claude, Global, InstalledVersion::Parsed(ceiling())),
                format!("GSD {GSD_CORE_SYNCED_TREE_VERSION} · global Claude"),
                Severity::Ok,
            ),
            (
                install(Codex, Global, InstalledVersion::Parsed(v(&newer))),
                format!(
                    "GSD {newer} · global Codex · newer than synced {GSD_CORE_SYNCED_TREE_VERSION}"
                ),
                Severity::Warning,
            ),
            (
                install(Claude, ProjectLocal, InstalledVersion::Parsed(v(OLDER))),
                format!(
                    "GSD {OLDER} · project-local Claude · older than {GSD_CORE_SYNCED_VERSION}"
                ),
                Severity::Info,
            ),
            (
                install(Codex, ProjectLocal, InstalledVersion::Unrecognised),
                "GSD (unrecognised VERSION) · project-local Codex".to_string(),
                Severity::Info,
            ),
            (
                install(ProjectRoot, ProjectLocal, InstalledVersion::Parsed(floor())),
                format!("GSD {GSD_CORE_SYNCED_VERSION} · project-local (root)"),
                Severity::Ok,
            ),
            (
                GsdInstallStatus::NotFound,
                format!("GSD not found · app synced to {GSD_CORE_SYNCED_TREE_VERSION}"),
                Severity::Info,
            ),
        ];
        for (status, text, severity) in cases {
            let (got, sev) = install_label(&status);
            assert_eq!(got, text);
            assert_eq!(sev, severity, "{text}");
            assert!(
                !got.contains("/secret"),
                "a label never carries the path: {got}"
            );
        }
    }

    #[test]
    fn startup_summary_names_the_global_gsd_install_against_the_synced_version() {
        use InstallRuntime::*;
        use InstallScope::*;
        let none: [&GsdInstallStatus; 0] = [];
        let newer = newer_str();
        let tree = GSD_CORE_SYNCED_TREE_VERSION;
        let cases = [
            (
                install(Claude, Global, InstalledVersion::Parsed(ceiling())),
                format!("GSD {tree} (global Claude) · app synced to gsd-core {tree}"),
            ),
            (
                install(Claude, Global, InstalledVersion::Parsed(v(&newer))),
                format!(
                    "GSD {newer} (global Claude) is newer than synced gsd-core {tree} — \
                     some formats may be unrecognised"
                ),
            ),
            (
                install(Codex, Global, InstalledVersion::Parsed(v(OLDER))),
                format!(
                    "GSD {OLDER} (global Codex) is older than this app's \
                     {GSD_CORE_SYNCED_VERSION} baseline"
                ),
            ),
            (
                install(Claude, Global, InstalledVersion::Unrecognised),
                format!("GSD (global Claude) has an unrecognised VERSION · app synced to gsd-core {tree}"),
            ),
            (
                GsdInstallStatus::NotFound,
                format!("No global GSD install found · app synced to gsd-core {tree}"),
            ),
        ];
        for (global, text) in cases {
            assert_eq!(startup_summary(&global, none), text);
        }
    }

    #[test]
    fn startup_summary_counts_project_local_gsd_installs() {
        use InstallRuntime::*;
        use InstallScope::*;
        let tree = GSD_CORE_SYNCED_TREE_VERSION;
        let global = GsdInstallStatus::NotFound;
        let base = format!("No global GSD install found · app synced to gsd-core {tree}");
        let local_ok = install(Claude, ProjectLocal, InstalledVersion::Parsed(ceiling()));
        let local_newer = install(
            Codex,
            ProjectLocal,
            InstalledVersion::Parsed(v(&newer_str())),
        );
        // A project resolving to the global install is not counted.
        let global_use = install(Claude, Global, InstalledVersion::Parsed(v(&newer_str())));

        assert_eq!(
            startup_summary(
                &global,
                [&local_ok, &global_use, &GsdInstallStatus::NotFound]
            ),
            format!("{base} · 1 project uses a project-local GSD")
        );
        assert_eq!(
            startup_summary(&global, [&local_ok, &local_newer, &global_use]),
            format!("{base} · 2 projects use a project-local GSD (1 newer)")
        );
    }

    #[test]
    fn newest_newer_than_synced_picks_the_highest_newer_gsd_install() {
        use InstallRuntime::*;
        use InstallScope::*;
        let c = ceiling();
        let a = format!("{}.0.0", c.major + 1);
        let b = format!("{}.1.0", c.major + 1);
        let statuses = [
            install(Claude, Global, InstalledVersion::Parsed(v(&a))),
            install(Codex, ProjectLocal, InstalledVersion::Parsed(v(&b))),
            install(Claude, ProjectLocal, InstalledVersion::Parsed(c.clone())),
            install(Claude, ProjectLocal, InstalledVersion::Unrecognised),
            GsdInstallStatus::NotFound,
        ];
        assert_eq!(newest_newer_than_synced(&statuses), Some(v(&b)));
        assert_eq!(newest_newer_than_synced(&statuses[2..]), None);
    }

    /// An ESC-prefixed VERSION is unrecognised, and nothing of it reaches a label.
    #[test]
    fn an_escape_in_a_version_file_never_reaches_the_label() {
        let root = TempDir::new().unwrap();
        write_version(root.path(), ".claude/gsd-core", b"\x1b[31m1.2.3");
        let status = detect_gsd_install(Some(root.path()), &InstallRoots::default());
        assert_eq!(found(&status).version, InstalledVersion::Unrecognised);
        let (label, _) = install_label(&status);
        assert!(!label.contains('\u{1b}'), "{label:?}");
        assert!(
            !label.contains("1.2.3"),
            "garbage content is never displayed: {label:?}"
        );
        assert!(label.contains("unrecognised VERSION"), "{label:?}");
    }
}
