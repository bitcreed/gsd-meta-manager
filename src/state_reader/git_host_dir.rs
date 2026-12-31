//! The folder git takes the settings of a read from.
//! Of the repository's own configuration a read uses only [`COPIED_KEYS`], through a per-read
//! [`HostGitDir`] named in `GIT_COMMON_DIR`, so git never opens its `config`, `hooks/` or
//! `config.worktree`. No folder, no git: there is no fallback to the repository's settings.
//! [`close_git_folders`] deletes folders still in use at exit.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Context;

use super::disk_status::open_regular_file;
use super::git_ops::{self, GitDirs, RepositoryQuestion};

/// Plain data that changes an answer shown to the user, compared without case; never a key that can
/// name a program, a remote or another config file.
pub(super) const COPIED_KEYS: &[&str] = &[
    "core.repositoryFormatVersion",
    "extensions.objectFormat",
    "extensions.refStorage",
    "core.fileMode",
    "core.symlinks",
    "core.ignoreCase",
    "core.precomposeUnicode",
    "core.trustctime",
    "core.checkStat",
    "core.autocrlf",
    "core.eol",
    "core.quotePath",
    "core.abbrev",
    "core.excludesFile",
    "core.attributesFile",
    "status.showUntrackedFiles",
    "status.renames",
    "diff.renames",
];

/// Keys saying how the repository is stored; their values are letters and digits.
const FORMAT_KEYS: &[&str] = &[
    "core.repositoryFormatVersion",
    "extensions.objectFormat",
    "extensions.refStorage",
];

/// Safe to leave out: git answers the same. Without `partialClone` (it names a remote) a missing
/// object is an error and nothing is fetched; `worktreeConfig` is followed by [`ask_settings`].
const EXTENSIONS_LEFT_OUT: &[&str] = &[
    "noop",
    "noop-v1",
    "preciousObjects",
    "partialClone",
    "worktreeConfig",
    "relativeWorktrees",
    "submodulePathConfig",
];

/// The files git reads from the folder beside its configuration, copied where they exist.
const COPIED_FILES: &[&str] = &["shallow", "info/exclude", "info/attributes", "info/grafts"];

const FILE_CAP: u64 = 1 << 20;

static FOLDERS: Folders = Folders::new();

/// Deletes the folders of running reads and makes no more; later reads fail without starting git.
/// For program exit; waits for nothing.
pub fn close_git_folders() {
    FOLDERS.close();
}

/// Every disk change that could revive or add to a deleted folder happens under the lock.
struct Folders(Mutex<InUse>);

struct InUse {
    closed: bool,
    paths: BTreeSet<PathBuf>,
}

impl Folders {
    const fn new() -> Folders {
        Folders(Mutex::new(InUse {
            closed: false,
            paths: BTreeSet::new(),
        }))
    }

    fn in_use(&self) -> MutexGuard<'_, InUse> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The locked set, while it still takes changes.
    fn open(&self) -> anyhow::Result<MutexGuard<'_, InUse>> {
        let in_use = self.in_use();
        anyhow::ensure!(
            !in_use.closed,
            "gsd-meta-manager is ending, so no git is read"
        );
        Ok(in_use)
    }

    fn make(&self, fill: impl FnOnce(&Path) -> anyhow::Result<()>) -> anyhow::Result<Folder<'_>> {
        let mut in_use = self.open()?;
        let folder = tempfile::Builder::new()
            .prefix("gsd-meta-manager-git-")
            .tempdir()
            .context("cannot make a folder for a git read")?;
        fill(folder.path())?;
        let path = folder.keep();
        in_use.paths.insert(path.clone());
        Ok(Folder { set: self, path })
    }

    fn close(&self) {
        let mut in_use = self.in_use();
        in_use.closed = true;
        for path in std::mem::take(&mut in_use.paths) {
            delete(&path);
        }
    }
}

struct Folder<'a> {
    set: &'a Folders,
    path: PathBuf,
}

impl Folder<'_> {
    fn path(&self) -> &Path {
        &self.path
    }

    /// Write the file `name` in the folder, unless the set is closed.
    fn write(&self, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
        let _open = self.set.open()?;
        write(&self.path.join(name), bytes)
    }
}

impl Drop for Folder<'_> {
    fn drop(&mut self) {
        let mut in_use = self.set.in_use();
        if in_use.paths.remove(&self.path) {
            delete(&self.path);
        }
    }
}

/// Without following links. `refs` goes first, so a git starting meanwhile finds no repository and
/// fails.
fn delete(folder: &Path) {
    let _ = std::fs::remove_dir(folder.join("refs"));
    if let Err(error) = std::fs::remove_dir_all(folder) {
        tracing::warn!("cannot delete {}: {error}", folder.display());
    }
}

/// Per read, readable by the owner only; must not be dropped before git has ended.
pub(crate) struct HostGitDir {
    folder: Folder<'static>,
    objects: PathBuf,
    settings: Arc<Settings>,
}

impl HostGitDir {
    /// Without a repository the folder is empty and git says what is missing.
    pub(crate) fn for_project(project_root: &Path) -> anyhow::Result<HostGitDir> {
        refuse_platform(cfg!(windows))?;
        match git_ops::git_dirs(project_root)? {
            Some(dirs) => Self::for_repository(project_root, &dirs),
            None => Self::with_settings(Arc::default()),
        }
    }

    pub(super) fn for_repository(
        project_root: &Path,
        dirs: &GitDirs,
    ) -> anyhow::Result<HostGitDir> {
        refuse_platform(cfg!(windows))?;
        let mut made = Self::with_settings(settings_of(project_root, dirs)?)?;
        for name in COPIED_FILES {
            if let Some(bytes) = read_if_there(&dirs.common.join(name))? {
                made.folder.write(name, &bytes)?;
            }
        }
        made.objects = dirs.common.join("objects");
        Ok(made)
    }

    fn with_settings(settings: Arc<Settings>) -> anyhow::Result<HostGitDir> {
        let folder = FOLDERS.make(|folder| {
            for name in ["refs", "objects", "info"] {
                let path = folder.join(name);
                std::fs::create_dir(&path)
                    .with_context(|| format!("cannot create {}", path.display()))?;
            }
            write(&folder.join("config"), &settings.config)
        })?;
        let objects = folder.path().join("objects");
        Ok(HostGitDir {
            folder,
            objects,
            settings,
        })
    }

    pub(crate) fn env(&self) -> [(&'static str, &Path); 2] {
        [
            ("GIT_COMMON_DIR", self.folder.path()),
            ("GIT_OBJECT_DIRECTORY", &self.objects),
        ]
    }

    /// Keeps git from starting inside the submodules `names`, where it would use their own
    /// configuration. Overrides the `ignore` of a `.gitmodules`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn pass_over_submodules(&self, names: &[&str]) -> anyhow::Result<()> {
        let path = self.folder.path().join("config");
        let mut config =
            std::fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
        for name in names {
            // git ends a name at the line end, and so would what is written here.
            anyhow::ensure!(
                !name.contains(['\n', '\0']),
                "the name of a submodule has a line end in it"
            );
            let name = name.replace('\\', "\\\\").replace('"', "\\\"");
            config.extend_from_slice(
                format!("[submodule \"{name}\"]\n\tignore = dirty\n").as_bytes(),
            );
        }
        self.folder.write("config", &config)
    }

    /// False where the repository defines a filter: a read does not run it, so files would be
    /// compared in the wrong form.
    pub(super) fn can_compare_files(&self) -> bool {
        !self.settings.has_filter
    }

    pub(crate) fn is_partial_clone(&self) -> bool {
        self.settings.is_partial_clone
    }

    /// `None` unless the settings name exactly one.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn promisor_remote(&self) -> Option<&str> {
        match self.settings.promisors.as_slice() {
            [only] => Some(only),
            _ => None,
        }
    }
}

/// An error where this way of reading a project was not tested.
fn refuse_platform(windows: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        !windows,
        "a project's git data is not read on Windows, because this has not been tested there"
    );
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    std::fs::write(path, bytes).with_context(|| format!("cannot write {}", path.display()))
}

/// `None` when absent; anything but a regular file of at most [`FILE_CAP`] is an error.
fn read_if_there(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    let read = || {
        let mut bytes = Vec::new();
        open_regular_file(path)?
            .take(FILE_CAP + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > FILE_CAP {
            return Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "larger than the read cap",
            ));
        }
        Ok(bytes)
    };
    match read() {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("cannot read {}", path.display())),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    config: Vec<u8>,
    has_filter: bool,
    is_partial_clone: bool,
    promisors: Vec<String>,
}

/// git's answer about its settings changes only with these bytes, or through an include.
#[derive(Clone, PartialEq, Eq)]
struct ConfigFiles {
    config: Option<Vec<u8>>,
    of_worktree: Option<Vec<u8>>,
}

impl ConfigFiles {
    fn read(dirs: &GitDirs) -> anyhow::Result<ConfigFiles> {
        Ok(ConfigFiles {
            config: read_if_there(&dirs.common.join("config"))?,
            of_worktree: read_if_there(&dirs.git_dir.join("config.worktree"))?,
        })
    }

    /// Whether another file may decide too.
    fn may_include(&self) -> bool {
        const INCLUDE: &[u8] = b"include";
        [&self.config, &self.of_worktree]
            .into_iter()
            .flatten()
            .any(|bytes| {
                bytes
                    .windows(INCLUDE.len())
                    .any(|part| part.eq_ignore_ascii_case(INCLUDE))
            })
    }
}

static KNOWN: Mutex<BTreeMap<GitDirs, (ConfigFiles, Arc<Settings>)>> = Mutex::new(BTreeMap::new());

/// git is asked again only when the config bytes change, or every time if they include another
/// file.
pub(super) fn settings_of(project_root: &Path, dirs: &GitDirs) -> anyhow::Result<Arc<Settings>> {
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let files = ConfigFiles::read(dirs)?;
    if let Some((from, settings)) = known().get(dirs) {
        if *from == files {
            return Ok(settings.clone());
        }
    }
    let settings = Arc::new(ask_settings(project_root, &files)?);
    if !files.may_include() && ConfigFiles::read(dirs)? == files {
        known().insert(dirs.clone(), (files, settings.clone()));
    }
    Ok(settings)
}

fn ask_settings(project_root: &Path, files: &ConfigFiles) -> anyhow::Result<Settings> {
    let ask = |question| git_ops::ask_repository(project_root, question);
    let mut answer = ask(RepositoryQuestion::Settings).map_err(|error| {
        // git says here why it does not read the repository at all, if that is the reason.
        ask(RepositoryQuestion::GitDir).err().unwrap_or(error)
    })?;
    let on = |entry: &(String, Option<&[u8]>)| {
        entry.0.eq_ignore_ascii_case("extensions.worktreeConfig") && is_true(entry.1)
    };
    if files.of_worktree.is_some() && entries(&answer).iter().any(on) {
        answer.extend(ask(RepositoryQuestion::WorktreeSettings)?);
    }
    settings_from(&entries(&answer))
}

/// In git's order; a key without a value has none.
fn entries(answer: &[u8]) -> Vec<(String, Option<&[u8]>)> {
    answer
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut halves = part.splitn(2, |byte| *byte == b'\n');
            let key = String::from_utf8_lossy(halves.next().unwrap_or_default());
            (key.into_owned(), halves.next())
        })
        .collect()
}

/// A key without a value is true.
fn is_true(value: Option<&[u8]>) -> bool {
    let Some(value) = value else {
        return true;
    };
    let value = String::from_utf8_lossy(value).trim().to_ascii_lowercase();
    match value.as_str() {
        "" | "false" | "no" | "off" => false,
        number => number.parse::<i64>() != Ok(0),
    }
}

fn settings_from(entries: &[(String, Option<&[u8]>)]) -> anyhow::Result<Settings> {
    let mut settings = Settings::default();
    for (key, value) in entries {
        // The subsection is the user's and keeps its case; git lowercases the rest.
        let (section, name) = key.split_once('.').unwrap_or((key, ""));
        settings.has_filter |= section.eq_ignore_ascii_case("filter");
        let promisor = if key.eq_ignore_ascii_case("extensions.partialClone") {
            Some(String::from_utf8_lossy(value.unwrap_or_default()).into_owned())
        } else if section.eq_ignore_ascii_case("remote") && is_true(*value) {
            let of_remote = name.rsplit_once('.');
            of_remote
                .filter(|(_, variable)| variable.eq_ignore_ascii_case("promisor"))
                .map(|(remote, _)| remote.to_owned())
        } else {
            None
        };
        if let Some(remote) = promisor {
            settings.is_partial_clone = true;
            if !settings.promisors.contains(&remote) {
                settings.promisors.push(remote);
            }
        }

        let Some(key) = listed(COPIED_KEYS, key) else {
            anyhow::ensure!(
                !section.eq_ignore_ascii_case("extensions")
                    || listed(EXTENSIONS_LEFT_OUT, name).is_some(),
                "the repository uses the extension {name:?}, which gsd-meta-manager does not \
                 know, so its git data is not read"
            );
            continue;
        };
        if FORMAT_KEYS.contains(&key) {
            let plain = value.is_some_and(|value| {
                !value.is_empty() && value.iter().all(u8::is_ascii_alphanumeric)
            });
            anyhow::ensure!(
                plain,
                "the repository's {key} is {:?}, which is not a name or a number",
                String::from_utf8_lossy(value.unwrap_or_default())
            );
        }
        let (section, name) = key.split_once('.').unwrap_or(("", key));
        let config = &mut settings.config;
        config.extend_from_slice(format!("[{section}]\n\t{name}").as_bytes());
        if let Some(value) = value {
            config.extend_from_slice(b" = ");
            config.extend(quoted(value));
        }
        config.push(b'\n');
    }
    Ok(settings)
}

fn listed(list: &[&'static str], name: &str) -> Option<&'static str> {
    list.iter()
        .find(|listed| listed.eq_ignore_ascii_case(name))
        .copied()
}

/// `value` as git's configuration parser reads it back unchanged.
fn quoted(value: &[u8]) -> Vec<u8> {
    let mut text = vec![b'"'];
    for byte in value {
        match byte {
            b'\\' => text.extend_from_slice(b"\\\\"),
            b'"' => text.extend_from_slice(b"\\\""),
            b'\n' => text.extend_from_slice(b"\\n"),
            b'\t' => text.extend_from_slice(b"\\t"),
            byte => text.push(*byte),
        }
    }
    text.push(b'"');
    text
}

// Pure tests only: this file is not on the spawn allowlist. Tests that ask git are in `git_ops`.
#[cfg(test)]
pub(super) use tests::config_from;

#[cfg(test)]
mod tests {
    use super::*;

    pub(in crate::state_reader) fn config_from(answer: &[u8]) -> anyhow::Result<Vec<u8>> {
        settings_from(&entries(answer)).map(|settings| settings.config)
    }

    #[test]
    fn only_listed_keys_are_copied() {
        let answer = b"core.repositoryformatversion\n1\0core.filemode\0core.pager\nless\0\
            filter.x.clean\ncat\0remote.origin.url\n/\0include.path\nother\0\
            extensions.objectformat\nsha256\0core.excludesfile\na \"b\"\0";
        let config = String::from_utf8(config_from(answer).unwrap()).unwrap();
        assert_eq!(
            config,
            "[core]\n\trepositoryFormatVersion = \"1\"\n[core]\n\tfileMode\n\
             [extensions]\n\tobjectFormat = \"sha256\"\n\
             [core]\n\texcludesFile = \"a \\\"b\\\"\"\n"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn submodule_names_are_written_as_git_reads_them() {
        let settings = settings_from(&entries(b"core.filemode\ntrue\0")).unwrap();
        let made = HostGitDir::with_settings(Arc::new(settings)).unwrap();
        made.pass_over_submodules(&["plain", "a.b", "a=b \"q\" \\x"])
            .unwrap();
        let config = made.folder.path().join("config");
        let text = "[core]\n\tfileMode = \"true\"\n\
            [submodule \"plain\"]\n\tignore = dirty\n\
            [submodule \"a.b\"]\n\tignore = dirty\n\
            [submodule \"a=b \\\"q\\\" \\\\x\"]\n\tignore = dirty\n";
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
        assert!(made.pass_over_submodules(&["a\nb"]).is_err());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    }

    #[test]
    fn closing_deletes_the_folders_in_use_and_makes_no_more() {
        let folders = Folders::new();
        let fill = |folder: &Path| write(&folder.join("config"), b"");
        let dropped = folders.make(fill).unwrap();
        let live = folders.make(fill).unwrap();
        let dropped_path = dropped.path().to_path_buf();
        let live_path = live.path().to_path_buf();
        drop(dropped);
        assert!(!dropped_path.exists());
        // Its name is free again: what is there now is not of this set.
        std::fs::create_dir(&dropped_path).unwrap();

        folders.close();

        let left_alone = dropped_path.exists();
        std::fs::remove_dir(&dropped_path).ok();
        assert!(left_alone, "a dropped folder was still listed");
        assert!(!live_path.exists(), "a folder in use was not deleted");
        assert!(folders.make(fill).is_err(), "a folder after closing");
        assert!(live.write("config", b"").is_err(), "a write after closing");
        assert!(!live_path.exists());
    }

    #[test]
    fn a_format_value_is_a_name_or_a_number() {
        for value in ["", "a b", "files\nx", "../x", "a\"b"] {
            for key in FORMAT_KEYS {
                let error = config_from(format!("{key}\n{value}\0").as_bytes()).unwrap_err();
                assert!(error.to_string().contains(key), "{error}");
            }
        }
        assert!(
            config_from(b"extensions.objectformat\0").is_err(),
            "no value"
        );
        assert!(config_from(b"extensions.objectformat\nsha256\0").is_ok());
    }

    #[test]
    fn an_extension_that_is_not_known_is_an_error_that_names_it() {
        for name in EXTENSIONS_LEFT_OUT {
            let name = name.to_ascii_lowercase();
            let config = config_from(format!("extensions.{name}\ntrue\0").as_bytes());
            assert!(config.unwrap().is_empty(), "{name}");
        }
        let error = config_from(b"extensions.nosuch\ntrue\0").unwrap_err();
        assert!(error.to_string().contains("nosuch"), "{error}");
    }

    #[test]
    fn filters_and_partial_clones_are_noticed() {
        let facts = |answer: &str| {
            let settings = settings_from(&entries(answer.as_bytes())).unwrap();
            (settings.has_filter, settings.is_partial_clone)
        };
        assert_eq!(facts("core.bare\nfalse\0remote.o.url\n/\0"), (false, false));
        assert_eq!(facts("filter.a.b.required\0"), (true, false));
        assert_eq!(facts("extensions.partialclone\no\0"), (false, true));
        assert_eq!(facts("remote.O.x.promisor\0"), (false, true));
        assert_eq!(facts("remote.o.promisor\nfalse\0"), (false, false));
    }

    #[test]
    fn projects_are_refused_on_windows_only() {
        assert!(refuse_platform(false).is_ok());
        let error = refuse_platform(true).unwrap_err().to_string();
        assert!(error.contains("not read on Windows"), "{error}");
    }

    #[test]
    fn values_that_git_takes_for_false() {
        for (value, wanted) in [
            (None, true),
            (Some("true"), true),
            (Some("On"), true),
            (Some("1"), true),
            (Some("no"), false),
            (Some("0"), false),
            (Some(""), false),
        ] {
            assert_eq!(is_true(value.map(str::as_bytes)), wanted, "{value:?}");
        }
    }

    #[test]
    fn a_file_that_is_not_regular_or_too_large_is_an_error_that_names_it() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_if_there(&dir.path().join("none")).unwrap(), None);
        let error = read_if_there(dir.path()).unwrap_err();
        let name = dir.path().display().to_string();
        assert!(error.to_string().contains(&name), "{error}");

        let file = dir.path().join("large");
        std::fs::write(&file, vec![b'x'; FILE_CAP as usize]).unwrap();
        assert!(read_if_there(&file).unwrap().is_some(), "at the cap");
        std::fs::write(&file, vec![b'x'; FILE_CAP as usize + 1]).unwrap();
        let error = format!("{:#}", read_if_there(&file).unwrap_err());
        assert!(error.contains("large") && error.contains("cap"), "{error}");
    }
}
