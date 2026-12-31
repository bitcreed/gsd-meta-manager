//! The folder git takes the settings of a read from.
//!
//! A read of a project's git data uses the settings of the user and of this program. Of
//! the repository's own configuration it uses the keys of [`COPIED_KEYS`]: plain data that
//! an answer depends on. For each read this program makes a folder ([`HostGitDir`]) with a
//! configuration that holds just these, and names it in `GIT_COMMON_DIR`. git then takes
//! `config`, `hooks/`, `info/` and `shallow` from the folder and does not open the
//! repository's own `config` or `config.worktree`. HEAD, the index and the refs still come
//! from the repository's git directory, and the objects from `GIT_OBJECT_DIRECTORY`.
//!
//! A read that gets no folder does not run git. There is no way back to the repository's
//! own settings.
//!
//! A read on a detached thread is not waited for when the program ends, so
//! [`close_git_folders`] deletes the folders still in use then.
//!
//! This module starts no process. It asks the repository for its settings through
//! [`git_ops::ask_repository`].

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::Context;

use super::disk_status::open_regular_file;
use super::git_ops::{self, GitDirs, RepositoryQuestion};

/// The keys of a repository's configuration that a read uses, without regard to case.
///
/// The rule: a key is listed when it is plain data and changes an answer shown to the
/// user. A key that can name a program, a remote or another configuration file is never
/// listed. A key that is not listed is left out.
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

/// The keys of [`COPIED_KEYS`] that say how the repository is stored. Their values are
/// letters and digits.
const FORMAT_KEYS: &[&str] = &[
    "core.repositoryFormatVersion",
    "extensions.objectFormat",
    "extensions.refStorage",
];

/// The extensions of a repository's format that a read can leave out: git gives the same
/// answers without them.
///
/// `partialClone` names a remote. Without it an object that is not there is an error, and
/// nothing is fetched. `worktreeConfig` is followed by [`ask_settings`].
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

/// The most that is read of one file of a git directory.
const FILE_CAP: u64 = 1 << 20;

/// The folders of this process that are in use.
static FOLDERS: Folders = Folders::new();

/// Delete the folders of the reads that are still running, and make no more: every later
/// read is an error and starts no git. For the end of the program. It waits for no read
/// and no git.
pub fn close_git_folders() {
    FOLDERS.close();
}

/// A set of folders that can be deleted at once. Every change on disk that could bring a
/// deleted folder back, or add to one being deleted, is made under its lock.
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

    /// A new folder in the temporary directory, filled by `fill`.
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

/// One folder of a set, deleted when dropped.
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

/// Delete a folder of a read, without following links. `refs` goes first: without it git
/// takes the folder for no repository, so a git that starts meanwhile fails.
fn delete(folder: &Path) {
    let _ = std::fs::remove_dir(folder.join("refs"));
    if let Err(error) = std::fs::remove_dir_all(folder) {
        tracing::warn!("cannot delete {}: {error}", folder.display());
    }
}

/// The folder of one read. It is made for that read, readable by its owner only, and
/// deleted when the value is dropped, which must not be before git has ended, or by
/// [`close_git_folders`].
pub(crate) struct HostGitDir {
    folder: Folder<'static>,
    objects: PathBuf,
    settings: Arc<Settings>,
}

impl HostGitDir {
    /// The folder for a read in the project at `project_root`. Without a repository there
    /// it is an empty one, and git says what is missing.
    pub(crate) fn for_project(project_root: &Path) -> anyhow::Result<HostGitDir> {
        refuse_platform(cfg!(windows))?;
        match git_ops::git_dirs(project_root)? {
            Some(dirs) => Self::for_repository(project_root, &dirs),
            None => Self::with_settings(Arc::default()),
        }
    }

    /// The folder for a read in the repository `dirs` of the project at `project_root`.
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

    /// The variables that make git use the folder.
    pub(crate) fn env(&self) -> [(&'static str, &Path); 2] {
        [
            ("GIT_COMMON_DIR", self.folder.path()),
            ("GIT_OBJECT_DIRECTORY", &self.objects),
        ]
    }

    /// Have git leave the files of the submodules `names` alone in the commands that use
    /// the folder.
    ///
    /// This setting has priority over the `ignore` of a `.gitmodules`. With it git compares
    /// the recorded commit of a submodule, but starts no git inside it to look at its files:
    /// that one would use the submodule's own configuration.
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

    /// Whether git can say which files of a checkout changed. It cannot where the
    /// project's own configuration defines a filter: a read does not run it, so git
    /// compares such a file in another form than the one that was committed.
    pub(super) fn can_compare_files(&self) -> bool {
        !self.settings.has_filter
    }

    /// Whether the repository may lack objects that its remote has.
    pub(crate) fn is_partial_clone(&self) -> bool {
        self.settings.is_partial_clone
    }

    /// The remote that has the objects a partial clone lacks, if the settings name exactly
    /// one.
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

/// The bytes of the file at `path`, `None` when there is none. Anything else than a
/// regular file of at most [`FILE_CAP`] is an error that names it.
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

/// What a repository's own configuration comes to for a read.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Settings {
    /// The configuration of the folder.
    config: Vec<u8>,
    /// The repository's own configuration defines a filter.
    has_filter: bool,
    /// The repository may lack objects that its remote has.
    is_partial_clone: bool,
    /// The remotes that are said to have them.
    promisors: Vec<String>,
}

/// The bytes of the two configuration files of a repository. git's answer about its
/// settings can only change when they do, or when they include another file.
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

/// The settings of the repositories read so far, each with the files they came from.
static KNOWN: Mutex<BTreeMap<GitDirs, (ConfigFiles, Arc<Settings>)>> = Mutex::new(BTreeMap::new());

/// The settings of the repository `dirs`. git is asked once for as long as the
/// configuration files keep their bytes, and every time when they include another file.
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

/// The keys and values of `git config --null --list`, in git's order. A key without a
/// value has none.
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

/// Whether git takes a value for true. A key without a value is.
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
        // Between the section and the name stands what the user chose: git gives it as
        // written, and the rest in lower case.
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

/// `name` as `list` spells it, if it is there.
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

// Pure tests only: this file is not on the spawn allowlist, and that holds for test code
// too. The tests that ask git are in `git_ops`.
#[cfg(test)]
pub(super) use tests::config_from;

#[cfg(test)]
mod tests {
    use super::*;

    /// The configuration made from a `git config --null --list` answer.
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
