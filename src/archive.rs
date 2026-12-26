use std::path::{Path, PathBuf};

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use crate::state_reader::gsd_install::compare_prerelease;
use crate::state_reader::phase_identity::{self, IdentityContext};
use crate::state_reader::phase_num::{letter_phase_key, PhaseNum};
use crate::text::Untrusted;

/// Depth levels for archive drill-down navigation.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ArchiveDepth {
    /// Level 0: List of milestones (v1.0, v1.1, ...)
    #[default]
    MilestoneList,
    /// Level 1: Phases within a selected milestone
    PhaseList { milestone: String },
    /// Level 2: Artifact files within a selected phase
    FileList { milestone: String, phase_idx: usize },
    /// Level 3: Viewing file content with markdown styling
    /// `phase_idx`: `None` = top-level file (entered from PhaseList),
    /// `Some(idx)` = phase file (entered from FileList)
    FileView {
        milestone: String,
        phase_idx: Option<usize>,
        file_idx: usize,
    },
}

/// Parsed milestone archive with top-level files and phase subdirectories.
#[derive(Debug, Clone)]
pub struct MilestoneArchive {
    pub version: String,
    pub top_level_files: Vec<ArchiveFile>,
    pub phases: Vec<PhaseArchive>,
}

/// A phase directory within a milestone archive.
///
/// **`name` and `display_name` are [`Untrusted`]** (D-21-19). `name` is the
/// slug half of a directory name under `.planning/archive/`, and
/// `display_name` is a `format!` over a Title-Cased rendering of that same
/// slug — so the untrusted bytes are in both, and the authored half of
/// `display_name` (`"Phase {padded}: "`) is escaped harmlessly along with them.
///
/// `number` orders the phases of a numeric or bracket project, without a letter
/// suffix (12 for `12A`). For a phase a custom id owns it is always 1 and nothing
/// reads it: those are ordered by their ids.
///
/// It is a [`PhaseNum`]: it survived [`PhaseNum::parse`] (digits and dots
/// only), which is a stronger guarantee than any carrier could give it. It was a
/// `u32`, which silently dropped every archived inserted phase (`07.1-…`) from
/// the Archive tab.
#[derive(Debug, Clone)]
pub struct PhaseArchive {
    pub number: PhaseNum,
    pub name: Untrusted,
    pub display_name: Untrusted,
    pub files: Vec<ArchiveFile>,
}

/// A single markdown file in the archive.
///
/// **`name` is [`Untrusted`]** (D-21-19): it is a file name read off disk from
/// a repository the user cloned, and `detail.rs`'s Archive tab draws it through
/// a `ListItem` — the widget family measured in 21-23 as PRESERVING the entire
/// invisible class, including `U+202E`.
#[derive(Debug, Clone)]
pub struct ArchiveFile {
    pub name: Untrusted,
    pub path: PathBuf,
}

/// Every parsed milestone archive the TUI holds, keyed **alias first,
/// milestone second**.
///
/// A type rather than a bare map because the bare map's key was misread. It
/// was a `HashMap<String, MilestoneArchive>` keyed by milestone (`"v1.2"`), and
/// debug session `archive-milestone-view-loading` found both of the defects
/// that key allowed: `App::prune_driver_maps` retained it by registered ALIAS,
/// so every entry was dropped on every 20-tick pass and the Archive tab's
/// drill-in flipped back to `Loading...` a few seconds after it loaded; and two
/// projects that both archived a `v1.2` shared one entry, so the second project
/// drew the first one's phases. Every method here names both halves of the key,
/// and the only pruning primitive is [`ArchiveCache::retain_aliases`], so
/// neither mistake can be spelled against this type.
#[derive(Debug, Default)]
pub struct ArchiveCache(
    std::collections::HashMap<String, std::collections::HashMap<String, MilestoneArchive>>,
);

impl ArchiveCache {
    /// `alias`'s archive of `milestone`, if it has been loaded.
    pub fn get(&self, alias: &str, milestone: &str) -> Option<&MilestoneArchive> {
        self.0.get(alias)?.get(milestone)
    }

    /// Store (or replace, on an in-place reload) `alias`'s archive of `milestone`.
    pub fn insert(&mut self, alias: String, milestone: String, data: MilestoneArchive) {
        self.0.entry(alias).or_default().insert(milestone, data);
    }

    /// The milestones loaded for `alias` — what an in-place refresh re-reads.
    pub fn loaded_milestones(&self, alias: &str) -> Vec<String> {
        self.0
            .get(alias)
            .map(|by_milestone| by_milestone.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Whether anything is held for `alias`.
    #[cfg(test)]
    pub(crate) fn has_alias(&self, alias: &str) -> bool {
        self.0.contains_key(alias)
    }

    /// Keep only the aliases `keep` accepts, dropping each rejected alias's
    /// archives whole. The prune's primitive: it is handed an ALIAS, never a
    /// milestone.
    pub fn retain_aliases(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.0.retain(|alias, _| keep(alias));
    }
}

/// Discover milestones by scanning for `v*-ROADMAP.md` files.
///
/// Returns sorted version strings like `["v1.0", "v1.1"]`.
/// Returns empty vec if the directory does not exist.
pub fn discover_milestones(milestones_dir: &Path) -> Vec<String> {
    if !milestones_dir.is_dir() {
        return Vec::new();
    }

    let entries = match std::fs::read_dir(milestones_dir) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };

    let mut versions: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('v') && name.ends_with("-ROADMAP.md") {
                Some(name.trim_end_matches("-ROADMAP.md").to_string())
            } else {
                None
            }
        })
        .collect();

    versions.sort_by(|a, b| compare_versions(a, b));

    versions
}

/// Order two milestone versions: by the numbers of the dotted part before the first
/// dash (each part counts with its leading digits), a pre-release before its release,
/// two pre-releases as semver orders them, and at last by the text.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    fn split(version: &str) -> (Vec<u64>, Option<&str>) {
        let version = version.trim_start_matches('v');
        let (release, pre) = match version.split_once('-') {
            Some((release, pre)) => (release, Some(pre)),
            None => (version, None),
        };
        let numbers = release.split('.').map(|part| {
            let end = part.bytes().take_while(u8::is_ascii_digit).count();
            part[..end].parse().unwrap_or(0)
        });
        (numbers.collect(), pre)
    }
    let ((release_a, pre_a), (release_b, pre_b)) = (split(a), split(b));
    release_a
        .cmp(&release_b)
        .then_with(|| match (pre_a, pre_b) {
            (Some(pre_a), Some(pre_b)) => compare_prerelease(pre_a, pre_b),
            _ => pre_a.is_none().cmp(&pre_b.is_none()),
        })
        .then_with(|| a.cmp(b))
}

/// The regular files in `dir` whose name `keep` accepts, by name. Empty when `dir`
/// cannot be read.
fn list_archive_files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<ArchiveFile> {
    let mut files: Vec<ArchiveFile> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            (keep(&name) && path.is_file()).then(|| ArchiveFile {
                name: Untrusted::from_untrusted_source(name),
                path: path.canonicalize().unwrap_or(path),
            })
        })
        .collect();
    // A sort ORDER, not something a human reads.
    files.sort_by(|a, b| {
        a.name
            .as_raw_for_logic_only()
            .cmp(b.name.as_raw_for_logic_only())
    });
    files
}

/// Load the archive of milestone `version`, its phases read under the project's phase
/// identity (D-15, PID-04).
///
/// Scans for top-level files matching `{version}-*` and phase directories under
/// `{version}-phases/`. The files of another milestone whose version starts the same
/// way (`v1.0-rc.2` beside `v1.0`) are left to that milestone.
pub fn load_milestone_archive_with(
    milestones_dir: &Path,
    version: &str,
    identity: &IdentityContext,
) -> MilestoneArchive {
    let prefix = format!("{version}-");
    let longer: Vec<String> = discover_milestones(milestones_dir)
        .into_iter()
        .filter(|other| other.starts_with(&prefix))
        .map(|other| format!("{other}-"))
        .collect();
    let top_level_files = list_archive_files(milestones_dir, |name| {
        name.starts_with(&prefix) && !longer.iter().any(|other| name.starts_with(other))
    });

    // Phases: scan {version}-phases/ directory
    let phases_dir = milestones_dir.join(format!("{}-phases", version));
    let phases = if phases_dir.is_dir() {
        collect_phases(&phases_dir, identity)
    } else {
        Vec::new()
    };

    MilestoneArchive {
        version: version.to_string(),
        top_level_files,
        phases,
    }
}

/// Where a milestone key points, as parsed by [`parse_milestone_key`].
///
/// Docs › Milestones used to read ONE planning directory (`.planning/`, one
/// `milestones/`), so a bare version was a unique identity. It now reads the
/// project's plus each parallel workstream's, and `v0.13` can be archived in
/// both, so the identity is (source planning directory, version). The key stays
/// a `String` because that is what `Action::ArchiveLoaded`, [`ArchiveDepth`] and
/// [`ArchiveCache`] carry; this type is the one way back from the string to a
/// path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MilestoneSource<'a> {
    /// An archived milestone of the project itself: `<planning>/milestones/`.
    /// The key is the bare version (`v1.2`), exactly as before workstreams.
    Root { version: &'a str },
    /// A workstream's ACTIVE milestone: its own planning directory,
    /// `<planning>/workstreams/<dir>/`. The key is `<dir>/`.
    Workstream { workstream: &'a str },
    /// A milestone a workstream archived:
    /// `<planning>/workstreams/<dir>/milestones/`. The key is `<dir>/<version>`.
    WorkstreamArchive {
        workstream: &'a str,
        version: &'a str,
    },
}

/// The key of a workstream's milestone: `<ws>/` for its active milestone,
/// `<ws>/<version>` for an archived one. The inverse of [`parse_milestone_key`].
pub fn workstream_milestone_key(workstream: &str, version: Option<&str>) -> String {
    format!("{workstream}/{}", version.unwrap_or(""))
}

/// One plain path component: non-empty, not `.` or `..`, and no separator.
fn is_plain_component(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains('/')
}

/// Parse a milestone key into where it points; `None` when it names no
/// directory this module may read.
///
/// The grammar follows the `scoped_phase_key` precedent (`/` cannot occur in a
/// directory name, so it is a safe separator):
///
/// - `v1.2` (no `/`): [`MilestoneSource::Root`];
/// - `<ws>/`: [`MilestoneSource::Workstream`];
/// - `<ws>/<version>`: [`MilestoneSource::WorkstreamArchive`].
///
/// Every component must be a plain name: empty, `.`, `..` and extra segments are
/// rejected, so a key can never walk out of the project (T-05h-01). Every
/// loader resolves a key through this function before it builds a path.
pub fn parse_milestone_key(key: &str) -> Option<MilestoneSource<'_>> {
    match key.split_once('/') {
        None => is_plain_component(key).then_some(MilestoneSource::Root { version: key }),
        Some((workstream, rest)) => {
            if !is_plain_component(workstream) {
                return None;
            }
            if rest.is_empty() {
                Some(MilestoneSource::Workstream { workstream })
            } else if is_plain_component(rest) {
                Some(MilestoneSource::WorkstreamArchive {
                    workstream,
                    version: rest,
                })
            } else {
                None
            }
        }
    }
}

/// The names of `planning_dir/workstreams/*` subdirectories, in name order.
/// Hidden and non-UTF-8 names are skipped; so is anything that is not a
/// directory. Empty when there is no `workstreams/` directory.
fn workstream_dir_names(planning_dir: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(planning_dir.join("workstreams")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

/// Every milestone Docs › Milestones lists for the project whose planning
/// directory is `planning_dir` (`<project>/.planning`), as keys for
/// [`load_milestone_by_key`].
///
/// The root's archived milestones come first, unchanged
/// ([`discover_milestones`] over `milestones/`). Then, for each workstream in
/// name order, its active milestone (`<ws>/`) and any milestones it archived
/// (`<ws>/<version>`). A project without `workstreams/` yields exactly
/// `discover_milestones(planning_dir/milestones)`.
pub fn discover_all_milestones(planning_dir: &Path) -> Vec<String> {
    let mut keys = discover_milestones(&planning_dir.join("milestones"));
    for workstream in workstream_dir_names(planning_dir) {
        let archived = discover_milestones(
            &planning_dir
                .join("workstreams")
                .join(&workstream)
                .join("milestones"),
        );
        keys.push(workstream_milestone_key(&workstream, None));
        keys.extend(
            archived
                .iter()
                .map(|version| workstream_milestone_key(&workstream, Some(version))),
        );
    }
    keys
}

/// Load the milestone a key from [`discover_all_milestones`] names.
///
/// The key is resolved through [`parse_milestone_key`] first; one that does not
/// parse loads nothing (an empty archive, no filesystem access).
pub fn load_milestone_by_key(planning_dir: &Path, key: &str) -> MilestoneArchive {
    match parse_milestone_key(key) {
        Some(MilestoneSource::Root { version }) => load_milestone_archive_with(
            &planning_dir.join("milestones"),
            version,
            &IdentityContext::load(planning_dir),
        ),
        Some(MilestoneSource::WorkstreamArchive {
            workstream,
            version,
        }) => {
            let ws_dir = planning_dir.join("workstreams").join(workstream);
            load_milestone_archive_with(
                &ws_dir.join("milestones"),
                version,
                &IdentityContext::load(&ws_dir),
            )
        }
        Some(MilestoneSource::Workstream { workstream }) => {
            load_workstream_milestone(&planning_dir.join("workstreams").join(workstream), key)
        }
        None => MilestoneArchive {
            version: key.to_string(),
            top_level_files: Vec::new(),
            phases: Vec::new(),
        },
    }
}

/// The file-name suffix of a milestone's per-repository release map:
/// `<version>-RELEASE-MAP.json`, next to `<version>-ROADMAP.md`
/// (gsd-core v1.24.0 `releaseMapArchivePath`, src/milestone-release-map.cts:182-185).
pub const RELEASE_MAP_SUFFIX: &str = "-RELEASE-MAP.json";

/// The most entries a release map may hold before the badge calls it unreadable
/// (gsd-core v1.24.0 `MAX_RELEASE_MAP_ENTRIES`, src/milestone-release-map.cts:18).
pub const MAX_RELEASE_MAP_ENTRIES: usize = 256;

/// What Docs › Milestones shows for a milestone's release map (gsd-core #5706,
/// epic #3628), as a badge after the milestone's row.
///
/// gsd-core's `milestone complete <version> --release-map <file> --confirm`
/// writes `<version>-RELEASE-MAP.json` into the milestone archive directory
/// (src/milestone.cts:1011-1012; the workstream base when `GSD_WORKSTREAM` is
/// set, so `.planning/workstreams/<ws>/milestones/`). The workflow passes it only
/// for `git.repo_tagging: per_repo` with sub-repos. The document is
/// `{ "version", "entries": [{ repo, release, reference, environment, status,
/// tag }] }` (src/milestone-release-map.cts:187-190, :35-42).
///
/// The badge carries counts and authored ASCII words only, never a string from
/// the file, so it needs no `Untrusted` carrier and the render-escape guard has
/// nothing to cover (quick task 261201-89k, I-89k-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseMapBadge {
    /// A usable map: how many repositories it records, and how many of them
    /// carry the tag (`tag` is `created` or `already_tagged`).
    Recorded { repos: usize, tagged: usize },
    /// A file is there but cannot be used (I-89k-3).
    Unreadable,
}

impl ReleaseMapBadge {
    /// The badge text: `release map: 3 repos, 2 tagged` (`repo` for exactly
    /// one) or `release map unreadable`. ASCII only (I-89k-7).
    pub fn label(&self) -> String {
        match *self {
            Self::Recorded { repos, tagged } => {
                let noun = if repos == 1 { "repo" } else { "repos" };
                format!("release map: {repos} {noun}, {tagged} tagged")
            }
            Self::Unreadable => "release map unreadable".to_string(),
        }
    }
}

/// Count a release-map document for the badge.
///
/// The document must be a JSON object whose `entries` member is an array of at
/// most [`MAX_RELEASE_MAP_ENTRIES`] objects, each with a non-blank string `repo`
/// that no other entry uses, else [`ReleaseMapBadge::Unreadable`]. These mirror
/// gsd-core's `validateReleaseMap` for the one field the counts rest on
/// (src/milestone-release-map.cts:89-101); the top-level `version` is ignored,
/// as `readArchivedReleaseMap` ignores it. `repos` is the entry count; `tagged`
/// counts entries whose `tag` is the string `created` or `already_tagged`.
///
/// Fields the badge does not read are deliberately NOT validated: unknown
/// fields, `status`, `release`, `reference`, `environment` and unknown `tag`
/// values are ignored, so a future gsd-core field cannot blank the badge. That
/// departs from upstream, which rejects unknown fields and out-of-enum values
/// (:82-87, :119-128) (I-89k-4).
pub fn parse_release_map(text: &str) -> ReleaseMapBadge {
    let Ok(serde_json::Value::Object(doc)) = serde_json::from_str::<serde_json::Value>(text) else {
        return ReleaseMapBadge::Unreadable;
    };
    let Some(serde_json::Value::Array(entries)) = doc.get("entries") else {
        return ReleaseMapBadge::Unreadable;
    };
    if entries.len() > MAX_RELEASE_MAP_ENTRIES {
        return ReleaseMapBadge::Unreadable;
    }
    let mut seen = std::collections::HashSet::new();
    let mut tagged = 0;
    for entry in entries {
        let Some(entry) = entry.as_object() else {
            return ReleaseMapBadge::Unreadable;
        };
        match entry.get("repo").and_then(serde_json::Value::as_str) {
            Some(repo) if !repo.trim().is_empty() && seen.insert(repo) => {}
            _ => return ReleaseMapBadge::Unreadable,
        }
        if matches!(
            entry.get("tag").and_then(serde_json::Value::as_str),
            Some("created" | "already_tagged")
        ) {
            tagged += 1;
        }
    }
    ReleaseMapBadge::Recorded {
        repos: entries.len(),
        tagged,
    }
}

/// Read `<milestones_dir>/<version>-RELEASE-MAP.json` for the badge: `None` when
/// there is no such file (upstream reads that as "no map", never an error),
/// `Some(Unreadable)` when it is there but cannot be read or used (I-89k-3).
///
/// Reads through [`crate::state_reader::disk_status::read_text_file`]: an
/// `O_NONBLOCK` open (a FIFO cannot park the discovery task), a regular-file
/// check on the open handle, and a 1 MiB cap on metadata and on the read, which
/// equals upstream's `MAX_RELEASE_MAP_FILE_BYTES` (I-89k-6). Never
/// `std::fs::read_to_string`: it is unbounded and blocks on a FIFO.
pub fn read_release_map(milestones_dir: &Path, version: &str) -> Option<ReleaseMapBadge> {
    let path = milestones_dir.join(format!("{version}{RELEASE_MAP_SUFFIX}"));
    match crate::state_reader::disk_status::read_text_file(&path) {
        Ok(text) => Some(parse_release_map(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(ReleaseMapBadge::Unreadable),
    }
}

/// The release-map badge of every milestone key that has a map on disk, keyed by
/// the milestone key. Keys without a map are absent. Blocking I/O: call it from
/// the discovery's background thread, never from the render path.
///
/// Each key is resolved through [`parse_milestone_key`] first, so a key can never
/// walk out of the project (T-89k-04).
pub fn release_map_badges(
    planning_dir: &Path,
    keys: &[String],
) -> std::collections::HashMap<String, ReleaseMapBadge> {
    let mut badges = std::collections::HashMap::new();
    for key in keys {
        let badge = match parse_milestone_key(key) {
            Some(MilestoneSource::Root { version }) => {
                read_release_map(&planning_dir.join("milestones"), version)
            }
            Some(MilestoneSource::WorkstreamArchive {
                workstream,
                version,
            }) => read_release_map(
                &planning_dir
                    .join("workstreams")
                    .join(workstream)
                    .join("milestones"),
                version,
            ),
            // An active workstream milestone is not archived yet, and a key
            // that does not parse names no directory.
            Some(MilestoneSource::Workstream { .. }) | None => None,
        };
        if let Some(badge) = badge {
            badges.insert(key.clone(), badge);
        }
    }
    badges
}

/// Output of gsd-core 1.24.0 `milestone complete v1.2 --release-map map.json
/// --confirm`, byte for byte (2-space indent, trailing newline); shared by the
/// unit tests here and the App-level tests.
#[cfg(test)]
pub(crate) const RELEASE_MAP_FIXTURE_GSD_1_24_0: &str = r#"{
  "version": "v1.2",
  "entries": [
    {
      "repo": "api",
      "release": "2.4.0",
      "reference": "abc1234",
      "environment": "production",
      "status": "released",
      "tag": "created"
    },
    {
      "repo": "web",
      "release": null,
      "reference": null,
      "environment": null,
      "status": "deployed",
      "tag": "already_tagged"
    },
    {
      "repo": "docs",
      "release": null,
      "reference": null,
      "environment": null,
      "status": "unreleased",
      "tag": "skipped"
    }
  ]
}
"#;

/// A workstream's ACTIVE milestone: the docs sitting directly in its planning
/// directory (`*.md`, plus `HANDOFF.json` when present; `config.json`,
/// `state.json` and `milestone.lock` are machine state, not docs) and its
/// `phases/`. Opened in place, so these are the files GSD itself edits.
fn load_workstream_milestone(ws_dir: &Path, key: &str) -> MilestoneArchive {
    let top_level_files = list_archive_files(ws_dir, |name| {
        name.ends_with(".md") || name == "HANDOFF.json"
    });

    let phases = collect_phases(&ws_dir.join("phases"), &IdentityContext::load(ws_dir));

    MilestoneArchive {
        version: key.to_string(),
        top_level_files,
        phases,
    }
}

/// Read every phase directory under `phases_dir` and order them: a custom project by
/// the identity order ([`IdentityContext::cmp`]), any other one as gsd-core's
/// `comparePhaseNum` does: by integer, then letter suffix (none first), then the rest
/// of the number (12, 12.1, 12A, 12A.1, 12B, 13).
fn collect_phases(phases_dir: &Path, identity: &IdentityContext) -> Vec<PhaseArchive> {
    let mut parsed: Vec<(PhaseArchive, String)> = std::fs::read_dir(phases_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let dir_name = e.file_name().to_string_lossy().to_string();
            parse_phase_entry(&dir_name, &e.path(), identity)
        })
        .collect();
    let label = |p: &PhaseArchive| p.display_name.as_raw_for_logic_only().to_string();
    if identity.is_custom() {
        parsed.sort_by(|(a, ida), (b, idb)| {
            identity.cmp(ida, idb).then_with(|| label(a).cmp(&label(b)))
        });
        return parsed.into_iter().map(|(phase, _)| phase).collect();
    }
    let letter = |id: &str| split_letter_suffix(id).map(|(_, letter)| letter);
    // Ties (the same bare number in two bracket milestones) order by label, so
    // the listing does not depend on `read_dir`.
    parsed.sort_by(|(a, ida), (b, idb)| {
        (a.number.major().cmp(&b.number.major()))
            .then_with(|| letter(ida).cmp(&letter(idb)))
            .then_with(|| a.number.cmp(&b.number))
            .then_with(|| label(a).cmp(&label(b)))
    });
    parsed.into_iter().map(|(phase, _)| phase).collect()
}

/// The text of `dir_name` after the phase id `id` and its dash: the slug. The
/// id may be spelled as written or normalized (`03` for `3`), and the name may
/// carry a project-code prefix; a bracket key is followed as the directory
/// wrote its phase token (`GSD.02-5-x` has the slug `x`). `None` when the name
/// does not carry the id and then a dash. Shared with the worktree phase
/// detector (D-15).
pub(crate) fn phase_dir_slug(
    dir_name: &str,
    id: &str,
    identity: &IdentityContext,
) -> Option<String> {
    if phase_identity::split_canonical(id).is_some() {
        let written = phase_identity::bracket_dir_token(dir_name)?;
        let after_milestone = dir_name.split_once('-')?.1;
        return Some(
            after_milestone
                .strip_prefix(written.as_str())?
                .strip_prefix('-')?
                .to_string(),
        );
    }
    let stripped = crate::state_reader::disk_status::strip_project_code_prefix(dir_name);
    let coded = identity.strip_code_prefix(dir_name);
    let normalized = crate::state_reader::disk_status::upstream_normalize_phase_name(id);
    for body in [dir_name, stripped, coded] {
        for prefix in [id, normalized.as_str()] {
            if let Some(rest) = body
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix('-'))
            {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// The number and the upper-case letter of a letter-suffixed phase id: 12.1 and `A`
/// for `12A.1`. `None` for any other id.
fn split_letter_suffix(id: &str) -> Option<(PhaseNum, char)> {
    let key = letter_phase_key(id)?;
    let at = key.find(|c: char| c.is_ascii_alphabetic())?;
    let letter = key[at..].chars().next()?;
    let number = PhaseNum::parse(&format!("{}{}", &key[..at], &key[at + 1..]))?;
    Some((number, letter))
}

/// Parse a phase directory name like "01-core-infrastructure" into a PhaseArchive and
/// the phase id it was read as.
///
/// Reads the phase through the identity layer (D-15): the numeric, decimal, `M-NN` or
/// letter-suffixed id, a bracket directory as its qualified key, and a custom
/// directory as the id that owns it. `None` for a directory that is no phase.
fn parse_phase_entry(
    dir_name: &str,
    dir_path: &Path,
    identity: &IdentityContext,
) -> Option<(PhaseArchive, String)> {
    // Archived directories live outside `phases/`, so a custom owner is found
    // from the directory's own `.phase-id` (T-40-11: lstat, size cap).
    let owner = if identity.is_custom() {
        let marker = phase_identity::read_marker(dir_path);
        identity.dir_owner_marked(dir_name, marker.as_deref())
    } else {
        None
    };
    let id = match &owner {
        Some(id) => id.clone(),
        None => identity.dir_phase_id(dir_name)?,
    };

    let (number, slug, label) = if let Some(number) = PhaseNum::parse(&id) {
        let slug = phase_dir_slug(dir_name, &id, identity)?;
        let label = number.padded();
        (number, slug, label)
    } else if let Some((_, token)) = phase_identity::split_canonical(&id) {
        // A bracket key: its bare token orders the phase, the display form
        // labels it.
        let slug = phase_dir_slug(dir_name, &id, identity)?;
        (PhaseNum::parse(&token)?, slug, identity.display_id(&id)?)
    } else if owner.is_some() && phase_identity::is_clean_id(&id) {
        let slug = phase_dir_slug(dir_name, &id, identity)?;
        (PhaseNum::from(1), slug, id.clone())
    } else {
        let (number, _) = split_letter_suffix(&id)?;
        let slug = phase_dir_slug(dir_name, &id, identity)?;
        (number, slug, id.clone())
    };

    // Convert kebab-case to Title Case
    let title = slug
        .split('-')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(c) => {
                    let upper: String = c.to_uppercase().collect();
                    upper + &chars.collect::<String>()
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let display_name = format!("Phase {}: {}", label, title);

    // List .md files in the phase directory
    let files = list_archive_files(dir_path, |name| name.ends_with(".md"));

    Some((
        PhaseArchive {
            number,
            name: Untrusted::from_untrusted_source(slug),
            // Wrapped at the END of the construction, once, rather than wrapping
            // `title` and re-interpolating: `display_name` is a single string whose
            // untrusted half is `title` and whose authored half is `"Phase {padded}: "`,
            // and escaping the whole thing leaves the authored half unchanged
            // (the invisible class contains no ASCII).
            display_name: Untrusted::from_untrusted_source(display_name),
            files,
        },
        id,
    ))
}

/// Render markdown text into styled ratatui Lines.
///
/// Supports: `#`/`##`/`###` headings, `**bold**` inline, triple-backtick
/// code blocks (DarkGray), and `- ` list items (rendered as-is).
///
/// # Every line is escaped here, and this is the ONE place it happens
///
/// This function is the single render for BOTH file viewers — the Archive tab's
/// `FileView` depth and the Browse tab's `View` depth — and what it draws is the
/// BODY of a markdown file read off disk from a repository the user cloned.
/// `ProjectViewCache::{archive_file_content, browser_file_content}` are
/// deliberately still `String` rather than `crate::text::Untrusted`, because a
/// file body is not a name and the carrier's accessors do not fit a value that
/// is split into lines and pattern-matched for markdown prefixes. **What closes
/// the gap that leaves is this function**, which every byte of both bodies flows
/// through.
///
/// The Backlog tab's content pane is a third consumer (debug
/// backlog-content-empty): its `BacklogItem::content` IS an `Untrusted`, and
/// the pane hands this function `as_raw_for_logic_only()` precisely so the
/// escape happens here, per line, rather than through `shown()` over the whole
/// body — which turns every `\n` into a visible `·` and draws one row.
///
/// Found by POPULATING `browser_file_content` in the render probe (21-25 T2),
/// not by reading. Verbatim, before this escape landed:
///
/// ```text
/// thread 'ui::screens::render_escape_guard::tests::the_screen_renders_identity_escaped' (719875) panicked at src/ui/screens/render_escape_guard.rs:1670:17:
/// DetailScreen (src/ui/screens/detail.rs) [Browse tab, file view] rendered ['\u{e0041}'] into the terminal buffer. Those characters render as nothing, so what the operator reads is not what the value is.
/// ```
///
/// **Escaped per LINE, never over the whole document**, because
/// `crate::text::strip_terminal_controls` replaces every C0 control with a
/// visible marker and `\n` is `0x0A` — escaping first and splitting second
/// would collapse the entire file into one row. Splitting first and escaping
/// each line leaves the markdown prefixes (`#`, backticks, `-`) untouched:
/// none of them is in either class.
pub fn render_markdown_lines(content: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut in_code_block = false;

    for raw_line in content.lines() {
        let escaped = crate::text::render_for_terminal(raw_line).to_string();
        let line = escaped.as_str();
        if line.starts_with("```") {
            in_code_block = !in_code_block;
            // Render the backtick delimiter itself in code block style
            lines.push(Line::from(Span::styled(
                line.to_string(),
                Style::default().fg(Color::DarkGray),
            )));
            continue;
        }

        if in_code_block {
            lines.push(Line::from(Span::styled(
                line.to_string(),
                Style::default().fg(Color::DarkGray),
            )));
            continue;
        }

        // Check headings (### before ## before #)
        if line.starts_with("### ") {
            let text = line.trim_start_matches("### ").to_string();
            lines.push(Line::from(Span::styled(
                text,
                Style::default()
                    .add_modifier(Modifier::BOLD)
                    .add_modifier(Modifier::DIM)
                    .add_modifier(Modifier::UNDERLINED),
            )));
        } else if line.starts_with("## ") {
            let text = line.trim_start_matches("## ").to_string();
            lines.push(Line::from(Span::styled(
                text,
                Style::default().add_modifier(Modifier::BOLD),
            )));
        } else if line.starts_with("# ") {
            let text = line.trim_start_matches("# ").to_string();
            lines.push(Line::from(Span::styled(
                text,
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            )));
        } else {
            lines.push(parse_inline_styles(line));
        }
    }

    lines
}

/// Parse inline `**bold**` markers into mixed Span sequences.
fn parse_inline_styles(line: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut remaining = line;
    let bold_style = Style::default().add_modifier(Modifier::BOLD);

    loop {
        match remaining.find("**") {
            None => {
                spans.push(Span::raw(remaining.to_string()));
                break;
            }
            Some(start) => {
                if start > 0 {
                    spans.push(Span::raw(remaining[..start].to_string()));
                }
                let after_open = &remaining[start + 2..];
                match after_open.find("**") {
                    None => {
                        // Unmatched **, render as-is
                        spans.push(Span::raw(remaining[start..].to_string()));
                        break;
                    }
                    Some(end) => {
                        let bold_text = &after_open[..end];
                        spans.push(Span::styled(bold_text.to_string(), bold_style));
                        remaining = &after_open[end + 2..];
                    }
                }
            }
        }
    }

    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`load_milestone_archive_with`] under the identity of the planning directory
    /// `milestones_dir` sits in, or as a plain numeric archive when it is not named
    /// `milestones`.
    fn load_milestone_archive(milestones_dir: &Path, version: &str) -> MilestoneArchive {
        let identity = match milestones_dir.parent() {
            Some(planning)
                if milestones_dir
                    .file_name()
                    .is_some_and(|n| n == "milestones") =>
            {
                IdentityContext::load(planning)
            }
            _ => IdentityContext::default(),
        };
        load_milestone_archive_with(milestones_dir, version, &identity)
    }

    /// An archived inserted phase (`07.1-…`) is listed, ordered between its
    /// neighbours, and labelled with GSD's padded spelling. A `u32` parse
    /// dropped it from the Archive tab entirely.
    #[test]
    fn archived_decimal_phases_are_listed_in_numeric_order() {
        let dir = tempfile::tempdir().unwrap();
        let phases = dir.path().join("v1.0-phases");
        for name in [
            "08-next",
            "07.1-inserted-fix",
            "07-consolidation",
            "10-later",
        ] {
            std::fs::create_dir_all(phases.join(name)).unwrap();
        }
        let archive = load_milestone_archive(dir.path(), "v1.0");
        let labels: Vec<&str> = archive
            .phases
            .iter()
            .map(|p| p.display_name.as_raw_for_logic_only())
            .collect();
        assert_eq!(
            labels,
            [
                "Phase 07: Consolidation",
                "Phase 07.1: Inserted Fix",
                "Phase 08: Next",
                "Phase 10: Later",
            ]
        );
    }

    /// A planning directory with `config` and `roadmap`, and one archived
    /// milestone `v1.0` holding `dirs` (each with an optional `.phase-id`).
    fn archive_project(
        config: &str,
        roadmap: &str,
        dirs: &[(&str, Option<&str>)],
    ) -> (tempfile::TempDir, MilestoneArchive) {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        std::fs::create_dir_all(&planning).unwrap();
        std::fs::write(planning.join("config.json"), config).unwrap();
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
        for (name, marker) in dirs {
            let dir = planning.join("milestones/v1.0-phases").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("x-PLAN.md"), "# x\n").unwrap();
            if let Some(id) = marker {
                std::fs::write(dir.join(".phase-id"), id).unwrap();
            }
        }
        let archive = load_milestone_by_key(&planning, "v1.0");
        (td, archive)
    }

    fn labels(archive: &MilestoneArchive) -> Vec<String> {
        archive
            .phases
            .iter()
            .map(|p| p.display_name.as_raw_for_logic_only().to_string())
            .collect()
    }

    /// The pre-existing misread: `03-01-alpha` of a milestone-prefixed project
    /// was phase `03` titled `01 Alpha`.
    #[test]
    fn a_milestone_prefixed_archive_dir_is_its_whole_mm_nn_id() {
        let (_td, archive) = archive_project(
            r#"{"phase_id_convention":"milestone-prefixed"}"#,
            "",
            &[("03-01-alpha", None), ("03-02-beta", None)],
        );
        assert_eq!(
            labels(&archive),
            ["Phase 03-01: Alpha", "Phase 03-02: Beta"]
        );
        assert_eq!(archive.phases[0].number, PhaseNum::parse("3-01").unwrap());
        assert_eq!(archive.phases[0].name.as_raw_for_logic_only(), "alpha");
    }

    #[test]
    fn an_archive_dir_with_a_project_code_lists_under_its_number() {
        let (_td, archive) = archive_project(
            r#"{"project_code":"ABC"}"#,
            "",
            &[
                ("ABC-02-core", None),
                ("ABC-01-setup", None),
                ("ABC-12A-fix", None),
                // The code without a phase, and a prefix that is not the code.
                ("ABC-notes", None),
                ("ZZ-02-other", None),
            ],
        );
        assert_eq!(
            labels(&archive),
            ["Phase 01: Setup", "Phase 02: Core", "Phase 12A: Fix"]
        );
        assert!(archive.phases.iter().all(|p| p.files.len() == 1));

        // A code with a dash of its own, also when the directory spells it in lower case.
        let (_td, archive) = archive_project(
            r#"{"project_code":"AUTH-X"}"#,
            "",
            &[("AUTH-X-01-setup", None), ("auth-x-02-core", None)],
        );
        assert_eq!(labels(&archive), ["Phase 01: Setup", "Phase 02: Core"]);
    }

    #[test]
    fn a_letter_suffixed_archive_dir_is_listed_in_order() {
        let (_td, archive) = archive_project(
            "{}",
            "",
            &[
                ("13-next", None),
                ("12B-late", None),
                ("12A.1-follow-up", None),
                ("12A-hotfix", None),
                ("12.1-inserted", None),
                ("12-base", None),
                // A word that starts with a digit is not a phase.
                ("2fa-login", None),
            ],
        );
        assert_eq!(
            labels(&archive),
            [
                "Phase 12: Base",
                "Phase 12.1: Inserted",
                "Phase 12A: Hotfix",
                "Phase 12A.1: Follow Up",
                "Phase 12B: Late",
                "Phase 13: Next",
            ]
        );
    }

    #[test]
    fn a_prerelease_is_listed_before_its_release_and_keeps_its_files() {
        let td = tempfile::tempdir().unwrap();
        let milestones = td.path().join(".planning/milestones");
        let versions = [
            "v1.0-rc.2",
            "v1.0-rc.10",
            "v1.0",
            "v1.1",
            "v2.0-alpha",
            "v2.0-beta",
            "v2.0",
        ];
        for version in versions.iter().rev() {
            touch(milestones.join(format!("{version}-ROADMAP.md")));
        }
        touch(milestones.join("v1.0-MILESTONE-AUDIT.md"));
        touch(milestones.join("v1.0-rc.2-REQUIREMENTS.md"));
        assert_eq!(discover_milestones(&milestones), versions);

        let load = |version| load_milestone_by_key(&td.path().join(".planning"), version);
        assert_eq!(
            top_names(&load("v1.0")),
            ["v1.0-MILESTONE-AUDIT.md", "v1.0-ROADMAP.md"]
        );
        assert_eq!(
            top_names(&load("v1.0-rc.2")),
            ["v1.0-rc.2-REQUIREMENTS.md", "v1.0-rc.2-ROADMAP.md"]
        );
    }

    #[test]
    fn a_bracket_archive_dir_lists_under_its_display_form() {
        let (_td, archive) = archive_project(
            r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            "",
            &[
                ("GSD.02-05-real-work", None),
                ("GSD.01-05-old", None),
                ("GSD.2-07-bad", None),
                ("notes", None),
            ],
        );
        assert_eq!(
            labels(&archive),
            ["Phase [GSD.01] 05: Old", "Phase [GSD.02] 05: Real Work"]
        );
        assert!(archive.phases.iter().all(|p| p.number == 5));
    }

    #[test]
    fn a_custom_archive_dir_lists_under_its_owner_id_in_identity_order() {
        let roadmap = "### Phase AUTH: Login\n\n### Phase PRODUCT-BOUNDARY: Boundary\n";
        let (_td, archive) = archive_project(
            r#"{"phase_naming":"custom","project_code":"CCM"}"#,
            roadmap,
            &[
                // Declared by the heading.
                ("CCM-PRODUCT-BOUNDARY-edges", None),
                ("CCM-AUTH-login", None),
                // No heading, owned by its own marker.
                ("RETIRED-old-things", Some("RETIRED")),
                // Owned by nobody: skipped, as before.
                ("misc", None),
                ("CCM-ZETA-x", None),
                ("CCM-2024-x", None),
            ],
        );
        assert_eq!(
            labels(&archive),
            [
                "Phase AUTH: Login",
                "Phase PRODUCT-BOUNDARY: Edges",
                "Phase RETIRED: Old Things"
            ]
        );
    }

    #[test]
    fn a_custom_project_with_no_archived_phases_is_empty_not_a_panic() {
        let (_td, archive) = archive_project(r#"{"phase_naming":"custom"}"#, "", &[]);
        assert!(archive.phases.is_empty());
    }

    // ── quick 261023-05h: workstream milestones ─────────────────────────────

    use std::path::PathBuf;

    fn touch(path: PathBuf) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "# x\n").unwrap();
    }

    /// The sentriq tree plus an archived root milestone `v0.11` and an archived
    /// `v0.13` under the v0.13 workstream (so `v0.13` exists only there).
    fn sentriq_planning() -> (tempfile::TempDir, PathBuf) {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        crate::state_reader::workstreams::write_sentriq_workstreams_fixture(
            &planning,
            chrono::Utc::now(),
        );
        touch(planning.join("milestones/v0.11-ROADMAP.md"));
        touch(planning.join("milestones/v0.11-phases/14-old/14-01-PLAN.md"));
        let ws13 = planning.join("workstreams/v0-13-public-beta/milestones");
        touch(ws13.join("v0.13-ROADMAP.md"));
        touch(ws13.join("v0.13-phases/16-beta-build-channel/16-01-PLAN.md"));
        (td, planning)
    }

    /// A field-by-field rendering of an archive, for equality (the type has no
    /// `PartialEq`).
    fn flatten(a: &MilestoneArchive) -> Vec<String> {
        let mut out = vec![format!("version={}", a.version)];
        for f in &a.top_level_files {
            out.push(format!(
                "top {} {}",
                f.name.as_raw_for_logic_only(),
                f.path.display()
            ));
        }
        for p in &a.phases {
            out.push(format!(
                "phase {} {} {}",
                p.number.padded(),
                p.name.as_raw_for_logic_only(),
                p.display_name.as_raw_for_logic_only()
            ));
            for f in &p.files {
                out.push(format!(
                    "  file {} {}",
                    f.name.as_raw_for_logic_only(),
                    f.path.display()
                ));
            }
        }
        out
    }

    fn top_names(a: &MilestoneArchive) -> Vec<&str> {
        a.top_level_files
            .iter()
            .map(|f| f.name.as_raw_for_logic_only())
            .collect()
    }

    #[test]
    fn discover_all_milestones_lists_root_archives_then_each_workstream() {
        let (_td, planning) = sentriq_planning();
        // v0.14's empty `milestones/archived-20261022-phases/` yields nothing.
        assert_eq!(
            discover_all_milestones(&planning),
            [
                "v0.11",
                "v0-13-public-beta/",
                "v0-13-public-beta/v0.13",
                "v0-14-voice-assistant/"
            ]
        );
    }

    #[test]
    fn load_a_workstream_active_milestone_lists_its_docs_and_phases_in_place() {
        let (_td, planning) = sentriq_planning();
        let ws14 =
            std::fs::canonicalize(planning.join("workstreams/v0-14-voice-assistant")).unwrap();
        let a = load_milestone_by_key(&planning, "v0-14-voice-assistant/");
        assert_eq!(a.version, "v0-14-voice-assistant/");
        // No HANDOFF.json (absent), and config.json / state.json / milestone.lock
        // are machine state, not docs.
        assert_eq!(
            top_names(&a),
            [
                "MILESTONE-CONTEXT.md",
                "REQUIREMENTS.md",
                "ROADMAP.md",
                "STATE.md"
            ]
        );
        let numbers: Vec<String> = a.phases.iter().map(|p| p.number.padded()).collect();
        assert_eq!(numbers, ["23", "24", "25", "26", "28"]);
        let p26 = a.phases.iter().find(|p| p.number.padded() == "26").unwrap();
        let files: Vec<&str> = p26
            .files
            .iter()
            .map(|f| f.name.as_raw_for_logic_only())
            .collect();
        for n in 1..=14 {
            assert!(
                files.contains(&format!("26-{n:02}-PLAN.md").as_str()),
                "{files:?}"
            );
        }
        assert!(files.contains(&"26-VERIFICATION.md"));
        for f in a
            .top_level_files
            .iter()
            .chain(a.phases.iter().flat_map(|p| p.files.iter()))
        {
            assert!(f.path.starts_with(&ws14), "{:?} escapes {ws14:?}", f.path);
        }
    }

    #[test]
    fn load_other_keys_resolve_under_their_own_directories() {
        let (_td, planning) = sentriq_planning();
        let a = load_milestone_by_key(&planning, "v0-13-public-beta/");
        assert!(
            top_names(&a).contains(&"HANDOFF.json"),
            "{:?}",
            top_names(&a)
        );
        let numbers: Vec<String> = a.phases.iter().map(|p| p.number.padded()).collect();
        assert_eq!(numbers, ["16", "17", "18", "19", "20", "21", "22"]);

        let archived = load_milestone_by_key(&planning, "v0-13-public-beta/v0.13");
        assert_eq!(top_names(&archived), ["v0.13-ROADMAP.md"]);
        assert_eq!(archived.phases.len(), 1);
        assert_eq!(archived.phases[0].number.padded(), "16");
        let base = std::fs::canonicalize(planning.join("workstreams/v0-13-public-beta/milestones"))
            .unwrap();
        for f in archived
            .top_level_files
            .iter()
            .chain(archived.phases[0].files.iter())
        {
            assert!(f.path.starts_with(&base), "{:?}", f.path);
        }

        // A bare version is the root's, unchanged.
        let root = load_milestone_by_key(&planning, "v0.11");
        assert_eq!(
            flatten(&root),
            flatten(&load_milestone_archive(
                &planning.join("milestones"),
                "v0.11"
            ))
        );
    }

    /// Every key discovery yields parses, and its load stays inside the
    /// directory the key names.
    #[test]
    fn every_discovered_key_parses_and_loads_only_from_the_directory_it_names() {
        let (_td, planning) = sentriq_planning();
        for key in discover_all_milestones(&planning) {
            let source = parse_milestone_key(&key).unwrap_or_else(|| panic!("{key} parses"));
            let base = match source {
                MilestoneSource::Root { .. } => planning.join("milestones"),
                MilestoneSource::Workstream { workstream } => {
                    planning.join("workstreams").join(workstream)
                }
                MilestoneSource::WorkstreamArchive { workstream, .. } => planning
                    .join("workstreams")
                    .join(workstream)
                    .join("milestones"),
            };
            let base = std::fs::canonicalize(base).unwrap();
            let a = load_milestone_by_key(&planning, &key);
            assert!(!a.top_level_files.is_empty(), "{key} loads something");
            for f in a
                .top_level_files
                .iter()
                .chain(a.phases.iter().flat_map(|p| p.files.iter()))
            {
                assert!(
                    f.path.starts_with(&base),
                    "{key}: {:?} not under {base:?}",
                    f.path
                );
            }
        }
    }

    #[test]
    fn a_key_that_could_leave_the_project_parses_to_nothing_and_loads_nothing() {
        let (_td, planning) = sentriq_planning();
        for key in ["", ".", "..", "../x/", "./", "x/..", "x/.", "a/b/c", "/v1"] {
            assert!(parse_milestone_key(key).is_none(), "{key:?} must not parse");
            let a = load_milestone_by_key(&planning, key);
            assert!(a.top_level_files.is_empty(), "{key:?}");
            assert!(a.phases.is_empty(), "{key:?}");
        }
    }

    #[test]
    fn milestone_keys_round_trip_through_the_grammar() {
        assert_eq!(workstream_milestone_key("ws", None), "ws/");
        assert_eq!(workstream_milestone_key("ws", Some("v1.0")), "ws/v1.0");
        assert!(matches!(
            parse_milestone_key("v1.2"),
            Some(MilestoneSource::Root { version: "v1.2" })
        ));
        assert!(matches!(
            parse_milestone_key("ws/"),
            Some(MilestoneSource::Workstream { workstream: "ws" })
        ));
        assert!(matches!(
            parse_milestone_key("ws/v1.0"),
            Some(MilestoneSource::WorkstreamArchive {
                workstream: "ws",
                version: "v1.0"
            })
        ));
    }

    #[test]
    fn a_flat_project_discovers_exactly_what_it_did_before() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        touch(planning.join("milestones/v1.0-ROADMAP.md"));
        touch(planning.join("milestones/v1.1-ROADMAP.md"));
        touch(planning.join("milestones/v1.10-ROADMAP.md"));
        assert_eq!(
            discover_all_milestones(&planning),
            discover_milestones(&planning.join("milestones"))
        );
        // And none at all.
        let empty = td.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert!(discover_all_milestones(&empty).is_empty());
    }

    // ── quick 261201-89k: release-map badge ─────────────────────────────────

    fn recorded(repos: usize, tagged: usize) -> ReleaseMapBadge {
        ReleaseMapBadge::Recorded { repos, tagged }
    }

    /// A document of `n` entries with distinct repos, each tagged `created`.
    fn release_map_of(n: usize) -> String {
        let entries: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"repo":"r{i}","tag":"created"}}"#))
            .collect();
        format!(r#"{{"version":"v1","entries":[{}]}}"#, entries.join(","))
    }

    #[test]
    fn release_map_fixture_counts_three_repos_two_tagged() {
        assert_eq!(
            parse_release_map(RELEASE_MAP_FIXTURE_GSD_1_24_0),
            recorded(3, 2)
        );
    }

    #[test]
    fn release_map_labels_name_counts_and_singular() {
        assert_eq!(
            parse_release_map(r#"{"version":"v1.5","entries":[]}"#).label(),
            "release map: 0 repos, 0 tagged"
        );
        assert_eq!(
            parse_release_map(r#"{"entries":[{"repo":"a","tag":"created"}]}"#).label(),
            "release map: 1 repo, 1 tagged"
        );
        assert_eq!(
            ReleaseMapBadge::Unreadable.label(),
            "release map unreadable"
        );
        assert!(ReleaseMapBadge::Unreadable.label().is_ascii());
    }

    #[test]
    fn release_map_without_a_version_is_still_read() {
        assert_eq!(
            parse_release_map(r#"{"entries":[{"repo":"a","tag":"already_tagged"}]}"#),
            recorded(1, 1)
        );
    }

    #[test]
    fn release_map_ignores_unknown_fields_and_values() {
        let text = r#"{
          "version": "v1", "future": [1, 2],
          "entries": [
            {"repo": "a", "url": "x", "status": "mystery", "tag": "created", "release": 7},
            {"repo": "b", "tag": "pending", "reference": {"k": 1}, "environment": []},
            {"repo": "c"},
            {"repo": "d", "tag": null}
          ]
        }"#;
        assert_eq!(parse_release_map(text), recorded(4, 1));
    }

    #[test]
    fn release_map_unusable_documents_are_unreadable() {
        let too_many = release_map_of(MAX_RELEASE_MAP_ENTRIES + 1);
        let cases: [(&str, &str); 12] = [
            ("empty", ""),
            ("not json", "not json"),
            ("input array shape", r#"[{"repo":"a"}]"#),
            ("no entries", r#"{"version":"v1"}"#),
            ("entries object", r#"{"entries":{}}"#),
            ("entry not an object", r#"{"entries":[1]}"#),
            ("no repo", r#"{"entries":[{"tag":"created"}]}"#),
            ("numeric repo", r#"{"entries":[{"repo":7}]}"#),
            ("blank repo", r#"{"entries":[{"repo":"  "}]}"#),
            (
                "duplicate repo",
                r#"{"entries":[{"repo":"a"},{"repo":"a"}]}"#,
            ),
            ("too many entries", too_many.as_str()),
            ("top-level scalar", "3"),
        ];
        for (name, text) in cases {
            assert_eq!(
                parse_release_map(text),
                ReleaseMapBadge::Unreadable,
                "{name}"
            );
        }
    }

    #[test]
    fn release_map_exactly_the_entry_cap_is_recorded() {
        let at_cap = release_map_of(MAX_RELEASE_MAP_ENTRIES);
        assert_eq!(
            parse_release_map(&at_cap),
            recorded(MAX_RELEASE_MAP_ENTRIES, MAX_RELEASE_MAP_ENTRIES)
        );
    }

    #[test]
    fn release_map_read_distinguishes_absent_from_unusable() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path();
        assert_eq!(read_release_map(dir, "v1.5"), None);

        std::fs::create_dir(dir.join("v1.5-RELEASE-MAP.json")).unwrap();
        assert_eq!(
            read_release_map(dir, "v1.5"),
            Some(ReleaseMapBadge::Unreadable)
        );

        std::fs::write(dir.join("v1.6-RELEASE-MAP.json"), vec![b' '; (1 << 20) + 1]).unwrap();
        assert_eq!(
            read_release_map(dir, "v1.6"),
            Some(ReleaseMapBadge::Unreadable)
        );

        std::fs::write(dir.join("v1.7-RELEASE-MAP.json"), [0xff, 0xfe, 0x7b]).unwrap();
        assert_eq!(
            read_release_map(dir, "v1.7"),
            Some(ReleaseMapBadge::Unreadable)
        );

        std::fs::write(
            dir.join("v1.8-RELEASE-MAP.json"),
            RELEASE_MAP_FIXTURE_GSD_1_24_0,
        )
        .unwrap();
        assert_eq!(read_release_map(dir, "v1.8"), Some(recorded(3, 2)));
    }

    #[test]
    fn release_map_badges_resolve_root_and_workstream_archives_only() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        for rel in [
            "milestones/v1.5-RELEASE-MAP.json",
            "workstreams/ws-a/milestones/v0.2-RELEASE-MAP.json",
            // Never reachable by a key: an active workstream milestone and a
            // traversal key read nothing.
            "workstreams/ws-a/-RELEASE-MAP.json",
            "x-RELEASE-MAP.json",
        ] {
            let path = planning.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, RELEASE_MAP_FIXTURE_GSD_1_24_0).unwrap();
        }
        let keys: Vec<String> = ["v1.5", "v1.6", "ws-a/", "ws-a/v0.2", "../x"]
            .into_iter()
            .map(String::from)
            .collect();
        let badges = release_map_badges(&planning, &keys);
        let mut found: Vec<&str> = badges.keys().map(String::as_str).collect();
        found.sort_unstable();
        assert_eq!(found, ["v1.5", "ws-a/v0.2"]);
        assert_eq!(badges["ws-a/v0.2"], recorded(3, 2));
    }
}
