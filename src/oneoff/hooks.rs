//! Which hooks of the project git may start for a run.
//!
//! When a run is started, [`record`] writes down the hooks the project has: the files of the
//! folder git takes hooks from, and the hooks its git config defines (`hook.<name>.command`,
//! git 2.54 and later). A landing compares them once more. A hook starts only when it is
//! proved to be the one that was recorded, and when the landed commits do not touch it.
//! Whatever cannot be proved does not start; the landing goes on and names it.
//!
//! What a driver run left changed is not the project's own until the owner accepts it
//! ([`open_in`]), so a hook among it is not recorded. While that is not known, no hook is.
//!
//! * [`ForMerge`] is for the fast-forward of the checkout, the user's own git. While every
//!   hook is proved that merge runs as the user would run it, except that it stashes nothing
//!   and stays out of submodules: a git in there would use settings a run can write. Otherwise
//!   git takes its hooks from a folder in the run dir, with one script for every hook that may
//!   start.
//! * [`git_for_run`] is for the launcher's own git commands that write to the project. They
//!   start no hook of the hooks folder, and of the git config's only those that are proved.
//!   While a driver run is or may be at work in the project, they can write only in the
//!   project's git directories, and so can the hooks they start.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::merge::clean_text;
use super::store::project_dir_for;
use crate::launcher::config_dir::driver_root;
use crate::launcher::host::bwrap_works;
use crate::launcher::process::run_bounded_with_stderr;
use crate::launcher::push::own_git::{own_project_data, OwnGitData};
use crate::launcher::push::planted::across_runs::{live_beside, open_in, Open};
use crate::launcher::push::planted::{hex, open_regular, path_key};
use crate::launcher::push::{self, GitRun};

/// The hooks the project had when the run was started, in the run dir.
pub(super) const RECORD_FILE: &str = "project-hooks.json";

/// What the name of the folder starts with that git takes hooks from while only some of the
/// project's may start.
pub(super) const SCRIPTS_PREFIX: &str = "hook-scripts.";

const VERSION: u32 = 1;

/// The hooks git starts by name from its hooks folder (`git help hooks`).
const HOOKS: &[&str] = &[
    "applypatch-msg",
    "commit-msg",
    "fsmonitor-watchman",
    "p4-changelist",
    "p4-post-changelist",
    "p4-pre-submit",
    "p4-prepare-changelist",
    "post-applypatch",
    "post-checkout",
    "post-commit",
    "post-index-change",
    "post-merge",
    "post-receive",
    "post-rewrite",
    "post-update",
    "pre-applypatch",
    "pre-auto-gc",
    "pre-commit",
    "pre-merge-commit",
    "pre-push",
    "pre-rebase",
    "pre-receive",
    "prepare-commit-msg",
    "proc-receive",
    "push-to-checkout",
    "reference-transaction",
    "sendemail-validate",
    "update",
];

/// The hooks a fast-forward starts.
const OF_A_FAST_FORWARD: &[&str] = &[
    "post-merge",
    "post-index-change",
    "reference-transaction",
    "pre-auto-gc",
];

/// The name of the folder in which husky keeps the hooks that git starts. Each of them runs
/// the project's own hook of the same name, one folder up.
const HUSKY_FOLDER: &str = "_";

const MAX_FILES: usize = 1000;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const MAX_DEPTH: usize = 8;
const MAX_LINKS: usize = 40;

/// The longest name or reason in a message.
const MAX_SHOWN: usize = 300;

const DIFF_BUDGET: Duration = Duration::from_secs(60);

// ------------------------------------------------------------------------- what is recorded

/// The hooks of a project at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Hooks {
    version: u32,
    /// The hooks folder, or why nothing is known about it.
    folder: Result<Folder, String>,
    /// The hooks in the git config by their name, or why nothing is known about them.
    configured: Result<ConfiguredHooks, String>,
}

/// Files by their path in a folder. `None` stands for one that the planted-file check had an
/// open finding for: it was there, and is not taken for the project's own.
type Files = BTreeMap<String, Option<File>>;

/// Hooks by their name, or why one is not known.
type ConfiguredHooks = BTreeMap<String, Result<Configured, String>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Folder {
    /// As git names it.
    path: String,
    /// Where it is, without links.
    leads_to: String,
    /// Its files at any depth, by their path in it.
    files: Files,
    /// The files one folder up when this is [`HUSKY_FOLDER`].
    above: Option<Files>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct File {
    /// Of the content behind links. `None` when a link leads to nothing.
    sha256: Option<String>,
    executable: bool,
    /// Where it is, without links.
    leads_to: String,
}

/// A hook the git config defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Configured {
    /// The sha256 of its settings in their order.
    settings: String,
    /// The files its command names. `None` for a name nothing has.
    files: BTreeMap<String, Option<File>>,
}

/// [`Hooks`] as they are now, with what a comparison needs besides.
struct Now {
    project: PathBuf,
    hooks: Hooks,
    /// The hooks folder.
    at: PathBuf,
    /// The hooks whose names a hook's own text has in it.
    names: BTreeMap<&'static str, BTreeSet<&'static str>>,
    /// The files the git config is read from, also those that are not there.
    configs: Vec<PathBuf>,
    /// The events each hook of the git config starts on, empty for one that is switched off,
    /// and the places its command names.
    commands: BTreeMap<String, Command>,
    /// Hooks of the git config whose name is not UTF-8.
    unreadable: BTreeSet<Vec<u8>>,
}

#[derive(Default)]
struct Command {
    events: Vec<String>,
    is_off: bool,
    places: Vec<PathBuf>,
}

/// Record the hooks `project` has in the run dir of a run that is about to start.
///
/// No sandbox of the run exists yet. What a driver run changed and the owner has not accepted
/// (`driver_root` has the record of that) is not taken for the project's own. No hook is
/// proved when that record cannot be read, when a launch could not write it, or when its
/// folder cannot be written now.
pub fn record(project: &Path, run_dir: &Path, driver_root: &Path) -> io::Result<()> {
    let project = fs::canonicalize(project)?;
    let id = run_dir.file_name().unwrap_or_default().to_string_lossy();
    let mut now = Now::look(&project);
    match open_in(driver_root, &project, &id) {
        Ok(open) if open.has_a_config() => now
            .hooks
            .forget("the planted-file check had an open finding for a git config of the project"),
        Ok(open) => now.leave_out(&open),
        Err(e) => now
            .hooks
            .forget(&format!("the planted-file record could not be used: {e}")),
    }
    let mut file = tempfile::NamedTempFile::new_in(run_dir)?;
    serde_json::to_writer(&mut file, &now.hooks)?;
    file.persist_noclobber(run_dir.join(RECORD_FILE))
        .map_err(|e| e.error)?;
    Ok(())
}

/// What [`record`] wrote for the run, or why that cannot be used.
fn recorded(run_dir: &Path) -> Result<Hooks, String> {
    let text = match fs::read(run_dir.join(RECORD_FILE)) {
        Ok(text) => text,
        // While a run dir is being removed it has another name.
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let mut aside = run_dir.as_os_str().to_owned();
            aside.push(super::ASIDE_SUFFIX);
            match fs::read(Path::new(&aside).join(RECORD_FILE)) {
                Ok(text) => text,
                Err(_) => return Err(NO_RECORD.to_owned()),
            }
        }
        Err(e) => {
            return Err(format!(
                "the record of the project's hooks could not be read: {e}"
            ))
        }
    };
    match serde_json::from_slice::<Hooks>(&text) {
        Ok(hooks) if hooks.version == VERSION => Ok(hooks),
        Ok(_) => Err("the record of the project's hooks has an unknown version".to_owned()),
        Err(e) => Err(format!(
            "the record of the project's hooks could not be read: {e}"
        )),
    }
}

impl Hooks {
    /// Nothing is known, because of `why`.
    fn forget(&mut self, why: &str) {
        self.folder = Err(why.to_owned());
        self.configured = Err(why.to_owned());
    }
}

impl Now {
    /// Look at the hooks of `project`, a path without links.
    fn look(project: &Path) -> Now {
        let mut now = Now::empty(project);
        now.hooks.folder = now.look_at_folder();
        now.hooks.configured = now.look_at_config();
        now
    }

    fn look_at_folder(&mut self) -> Result<Folder, String> {
        self.at = hooks_folder(&self.project)?;
        let room = Room::new();
        let failed = |e: io::Error| format!("{}: {e}", self.at.display());
        let files = files_in(&self.at, &room, None).map_err(failed)?;
        let above = match self.above() {
            Some(above) => Some(files_in(above, &room, Some(HUSKY_FOLDER)).map_err(failed)?),
            None => None,
        };
        for hook in HOOKS {
            let own = self.at.join(hook);
            let up = self.above().map(|above| above.join(hook));
            let named = [Some(own), up]
                .into_iter()
                .flatten()
                .flat_map(|path| hooks_named_in(&path))
                .filter(|name| name != hook)
                .collect();
            self.names.insert(hook, named);
        }
        Ok(Folder {
            path: path_key(&self.at),
            leads_to: path_key(&real(&self.at)),
            files,
            above,
        })
    }

    /// The folder that has the project's own hooks in husky's layout.
    fn above(&self) -> Option<&Path> {
        let is_husky = self.at.file_name() == Some(OsStr::new(HUSKY_FOLDER));
        is_husky.then(|| self.at.parent()).flatten()
    }

    fn look_at_config(&mut self) -> Result<ConfiguredHooks, String> {
        let config = Config::of(&self.project)?;
        self.configs = config.files;
        let mut configured = ConfiguredHooks::new();
        for (name, settings) in config.hooks {
            let Ok(name) = String::from_utf8(name.clone()) else {
                self.unreadable.insert(name);
                continue;
            };
            let mut digest = Sha256::new();
            let mut command = Command::default();
            let mut words = Ok(Vec::new());
            for (variable, value) in &settings {
                digest.update(variable);
                if let Some(value) = value {
                    digest.update(b"\n");
                    digest.update(value);
                }
                digest.update(b"\0");
                let value = value.as_deref().unwrap_or_default();
                match variable.as_slice() {
                    b"command" => words = std::str::from_utf8(value).map(words_of),
                    b"event" => command.events.push(text(value)),
                    b"enabled" => command.is_off = is_false(value),
                    _ => {}
                }
            }
            let files = match words {
                Ok(words) => {
                    command.places = places_of(&self.project, &words);
                    files_at(&command.places)
                }
                Err(_) => Err("its command is not UTF-8".to_owned()),
            };
            let settings = hex(&digest.finalize());
            let hook = files.map(|files| Configured { settings, files });
            configured.insert(name.clone(), hook);
            self.commands.insert(name, command);
        }
        Ok(configured)
    }

    /// Take out what is `open`.
    fn leave_out(&mut self, open: &Open) {
        let is_open = |path: &Path| way_to(path).iter().any(|step| open.has(step));
        let (at, above) = (self.at.clone(), self.above().map(Path::to_path_buf));
        if let Ok(folder) = &mut self.hooks.folder {
            for (name, file) in &mut folder.files {
                if is_open(&at.join(name)) {
                    *file = None;
                }
            }
            if let (Some(files), Some(above)) = (&mut folder.above, above) {
                for (name, file) in files {
                    if is_open(&above.join(name)) {
                        *file = None;
                    }
                }
            }
        }
        if let Ok(configured) = &mut self.hooks.configured {
            for (name, hook) in configured {
                let places = &self.commands[name].places;
                if places.iter().any(|place| is_open(place)) {
                    let why = "the planted-file check had an open finding for a file it names";
                    *hook = Err(why.to_owned());
                }
            }
        }
    }
}

/// The folder git takes the hooks of `project` from, with the user's own configuration.
fn hooks_folder(project: &Path) -> Result<PathBuf, String> {
    let args: Vec<OsString> = vec![
        "-C".into(),
        project.into(),
        "rev-parse".into(),
        "--git-path".into(),
        "hooks".into(),
    ];
    let (answer, line) = run_bounded_with_stderr("git", &args, None, MERGE_ENV, push::GIT_QUICK)
        .ok_or_else(|| "git did not name the hooks folder".to_owned())?;
    let path = answer.stdout.strip_suffix(b"\n").unwrap_or_default();
    if !answer.status.success() || path.is_empty() {
        let line = push::redact_urls(&line);
        return Err(format!("git did not name the hooks folder: {line}"));
    }
    Ok(project.join(OsStr::from_bytes(path)))
}

/// The environment of the user's own merge, and of the question which hooks it starts. The
/// commits are read as they are ([`push::COMMITS_AS_THEY_ARE`]), so the hooks of that merge see
/// them that way too.
pub(super) const MERGE_ENV: &[(&str, &str)] = &[
    ("GIT_TERMINAL_PROMPT", "0"),
    push::COMMITS_AS_THEY_ARE[0],
    push::COMMITS_AS_THEY_ARE[1],
];

/// The settings of every git that writes in the project, before the others. The commit-graph
/// there may be a driver run's. Without the grafts ([`push::COMMITS_AS_THEY_ARE`]) maintenance
/// would clean away what only a graft of the user holds; the next command he types does it.
fn settings() -> Vec<OsString> {
    let settings = push::NO_COMMIT_GRAPH.iter().chain(push::NO_MAINTENANCE);
    settings.map(OsString::from).collect()
}

// ----------------------------------------------------------------------------- looking at files

/// How much more may be read. Hooks of a project that has more are not known.
struct Room {
    files: Cell<usize>,
    bytes: Cell<u64>,
}

impl Room {
    fn new() -> Room {
        Room {
            files: Cell::new(MAX_FILES),
            bytes: Cell::new(MAX_BYTES),
        }
    }

    fn take(&self, bytes: u64) -> io::Result<()> {
        let files = self.files.get().checked_sub(1);
        let bytes = self.bytes.get().checked_sub(bytes);
        let (Some(files), Some(bytes)) = (files, bytes) else {
            return Err(io::Error::other("there are too many or too large files"));
        };
        self.files.set(files);
        self.bytes.set(bytes);
        Ok(())
    }
}

/// The files in `folder` at any depth, without its entry `except`. No files when
/// it is no folder.
fn files_in(folder: &Path, room: &Room, except: Option<&str>) -> io::Result<Files> {
    let mut files = Files::new();
    let mut folders = vec![(folder.to_path_buf(), PathBuf::new(), 0)];
    while let Some((folder, rel, depth)) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e)
                if depth == 0
                    && matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                break
            }
            Err(e) => return Err(e),
        };
        for entry in entries {
            let name = entry?.file_name();
            if depth == 0 && except.is_some_and(|except| name == except) {
                continue;
            }
            let (path, rel) = (folder.join(&name), rel.join(&name));
            if path.is_dir() {
                if depth == MAX_DEPTH {
                    return Err(io::Error::other("the folders in it are too deep"));
                }
                room.take(0)?;
                folders.push((path, rel, depth + 1));
                continue;
            }
            let rel = rel
                .to_str()
                .ok_or_else(|| io::Error::other("a name in it is not UTF-8"))?;
            files.insert(rel.to_owned(), file_at(&path, room)?);
        }
    }
    Ok(files)
}

/// The files at `places`, `None` for a place where nothing is.
fn files_at(places: &[PathBuf]) -> Result<BTreeMap<String, Option<File>>, String> {
    let room = Room::new();
    let mut files = BTreeMap::new();
    for place in places {
        let failed = |e: io::Error| format!("{}: {e}", place.display());
        if place.is_dir() {
            for (name, file) in files_in(place, &room, None).map_err(failed)? {
                files.insert(path_key(&place.join(name)), file);
            }
        } else {
            files.insert(path_key(place), file_at(place, &room).map_err(failed)?);
        }
    }
    Ok(files)
}

/// The file at `path`, `None` when nothing has that name.
fn file_at(path: &Path, room: &Room) -> io::Result<Option<File>> {
    let is_missing = |e: &io::Error| {
        matches!(
            e.kind(),
            ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidInput
        )
    };
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(e) if is_missing(&e) => return Ok(None),
        Err(e) => return Err(e),
    }
    let leads_to = path_key(&real(path));
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if is_missing(&e) => {
            return Ok(Some(File {
                sha256: None,
                executable: false,
                leads_to,
            }))
        }
        Err(e) => return Err(e),
    };
    // A device or a pipe has no content to compare.
    if !meta.is_file() {
        return Ok(Some(File {
            sha256: None,
            executable: false,
            leads_to,
        }));
    }
    room.take(meta.len())?;
    let mut digest = Sha256::new();
    let mut file = open_regular(path)?.take(MAX_BYTES);
    let mut part = [0u8; 16 * 1024];
    loop {
        let read = file.read(&mut part)?;
        if read == 0 {
            break;
        }
        digest.update(&part[..read]);
    }
    Ok(Some(File {
        sha256: Some(hex(&digest.finalize())),
        executable: meta.permissions().mode() & 0o111 != 0,
        leads_to,
    }))
}

/// The hooks whose names are in the text of `path`.
fn hooks_named_in(path: &Path) -> Vec<&'static str> {
    let mut text = Vec::new();
    let read = open_regular(path).and_then(|file| file.take(MAX_BYTES).read_to_end(&mut text));
    if read.is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&text);
    let mut named = HOOKS.to_vec();
    named.retain(|name| text.contains(name));
    named
}

/// Every link on the way to what `path`, which is absolute, leads to, and at last that place
/// itself. No link is in the folders above any of them.
fn way_to(path: &Path) -> Vec<PathBuf> {
    let mut way = Vec::new();
    let mut at = PathBuf::from("/");
    let mut rest: VecDeque<OsString> = parts(path);
    while let Some(part) = rest.pop_front() {
        match part.as_bytes() {
            b"/" => at = PathBuf::from("/"),
            b"." => {}
            b".." => {
                at.pop();
            }
            _ => {
                at.push(&part);
                let Ok(target) = fs::read_link(&at) else {
                    continue;
                };
                way.push(at.clone());
                if way.len() > MAX_LINKS {
                    return way;
                }
                at.pop();
                let mut target = parts(&target);
                target.append(&mut rest);
                rest = target;
            }
        }
    }
    way.push(at);
    way
}

fn parts(path: &Path) -> VecDeque<OsString> {
    path.components()
        .map(Component::as_os_str)
        .map(OsStr::to_owned)
        .collect()
}

/// Where `path` leads to, also when nothing is there.
fn real(path: &Path) -> PathBuf {
    way_to(path).pop().unwrap_or_default()
}

// ------------------------------------------------------------------------- the git config

/// The settings of one hook in their order. A variable without a `=` has no value.
type Settings = Vec<(Vec<u8>, Option<Vec<u8>>)>;

/// What the git config of a project says about hooks.
#[derive(Default)]
struct Config {
    hooks: BTreeMap<Vec<u8>, Settings>,
    files: Vec<PathBuf>,
}

impl Config {
    fn of(project: &Path) -> Result<Config, String> {
        let failed = |e: io::Error| format!("the git config of the project: {e}");
        let mut out = tempfile::tempfile().map_err(failed)?;
        let list = ["config", "--list", "--show-origin", "-z"];
        let mut args: Vec<OsString> = vec!["-C".into(), project.into()];
        args.extend(list.iter().map(OsString::from));
        let asked = push::git_to_file(args, out.try_clone().map_err(failed)?, push::GIT_QUICK);
        if !asked.success {
            return Err(format!(
                "git could not list the config of the project: {}",
                push::redact_urls(&asked.last_error)
            ));
        }
        let mut listed = Vec::new();
        out.seek(SeekFrom::Start(0)).map_err(failed)?;
        out.read_to_end(&mut listed).map_err(failed)?;
        Ok(Config::parse(project, &listed))
    }

    /// Read `<origin> NUL <key> [LF <value>] NUL ...`.
    fn parse(project: &Path, listed: &[u8]) -> Config {
        let mut config = Config::default();
        let mut parts = listed.split(|byte| *byte == 0);
        while let (Some(origin), Some(entry)) = (parts.next(), parts.next()) {
            let from = origin
                .strip_prefix(b"file:")
                .map(|path| project.join(OsStr::from_bytes(path)));
            let (key, value) = match entry.iter().position(|byte| *byte == b'\n') {
                Some(at) => (&entry[..at], Some(&entry[at + 1..])),
                None => (entry, None),
            };
            if let (true, Some(value), Some(from)) = (is_include(key), value, &from) {
                let folder = from.parent().unwrap_or(project);
                config.add(folder.join(OsStr::from_bytes(value)));
            }
            if let Some(from) = from {
                config.add(from);
            }
            let Some(rest) = key.strip_prefix(b"hook.") else {
                continue;
            };
            if let Some(dot) = rest.iter().rposition(|byte| *byte == b'.') {
                let settings = config.hooks.entry(rest[..dot].to_vec()).or_default();
                settings.push((rest[dot + 1..].to_vec(), value.map(<[u8]>::to_vec)));
            }
        }
        config
    }

    fn add(&mut self, file: PathBuf) {
        if !self.files.contains(&file) {
            self.files.push(file);
        }
    }
}

/// Whether the value of `key` is the path of a file to include.
fn is_include(key: &[u8]) -> bool {
    key == b"include.path" || key.starts_with(b"includeif.") && key.ends_with(b".path")
}

/// Whether git reads the value of a switch as `false`.
fn is_false(value: &[u8]) -> bool {
    let value = text(value).to_ascii_lowercase();
    matches!(value.as_str(), "" | "0" | "false" | "no" | "off")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// What may name a file in the shell command of a hook: the text between the characters that
/// end a word or quote it. The target of a `>` is left out, the hook writes that itself.
fn words_of(command: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut is_target = false;
    for c in command.chars().chain([' ']) {
        if !c.is_whitespace() && !"'\"`;&|<>(){}$=,:\\".contains(c) {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            let word = std::mem::take(&mut word);
            let is_path = !matches!(word.as_str(), "." | ".." | "/");
            if !std::mem::take(&mut is_target) && is_path && !words.contains(&word) {
                words.push(word);
            }
        }
        match c {
            '>' => is_target = true,
            '(' | ';' => is_target = false,
            _ => {}
        }
    }
    words
}

/// The places `words` may stand for, in `project` and in the folders of it they name. A folder
/// counts only when its word has a `/` in it, so that `make test` does not name `test`.
fn places_of(project: &Path, words: &[String]) -> Vec<PathBuf> {
    // `scripts/*.sh` stands for the files in `scripts`.
    let plain = |word: &str| -> String {
        let is_pattern = |part: &&str| part.contains(['*', '?', '[']);
        match word.split('/').position(|part| is_pattern(&part)) {
            Some(at) => word
                .split('/')
                .take(at)
                .fold(String::new(), |mut all, part| {
                    all.push_str(part);
                    all.push('/');
                    all
                }),
            None => word.to_owned(),
        }
    };
    let words: Vec<String> = words.iter().map(|word| plain(word)).collect();
    let below = |folder: &Path, word: &str| folder.join(word.trim_start_matches('/'));
    let mut folders = vec![project.to_path_buf()];
    for word in &words {
        let folder = below(project, word);
        if folder.is_dir() && real(&folder) != project {
            folders.push(folder);
        }
    }
    let mut places: Vec<PathBuf> = Vec::new();
    let mut add = |place: PathBuf| {
        if !places.contains(&place) {
            places.push(place);
        }
    };
    for word in words.iter().filter(|word| !word.is_empty()) {
        if word.starts_with('/') && !Path::new(word).is_dir() {
            add(PathBuf::from(word));
        }
        for folder in &folders {
            let place = below(folder, word);
            if real(&place) != project && (word.contains('/') || !place.is_dir()) {
                add(place);
            }
        }
    }
    places
}

// --------------------------------------------------------------------- what a landing changes

/// The names the landed commits change, by their form in ASCII lower case: a file system may
/// not tell the cases apart.
#[derive(Default)]
struct Changed(BTreeMap<String, String>);

impl Changed {
    fn between(project: &Path, tip: &str, new: &str) -> Result<Changed, String> {
        let args = ["--no-relative", "--name-only", "-z"];
        let listed = push::git(
            super::land::diff_args(project, &args, tip, new),
            DIFF_BUDGET,
        );
        if !listed.success {
            return Err(format!(
                "git could not list what the landed commits change: {}",
                push::redact_urls(&listed.last_error)
            ));
        }
        if listed.stdout.contains('\u{fffd}') {
            return Err("the landed commits change a file whose name is not UTF-8".to_owned());
        }
        let names = listed.stdout.split('\0').filter(|name| !name.is_empty());
        let by_form = names.map(|name| (name.to_ascii_lowercase(), name.to_owned()));
        Ok(Changed(by_form.collect()))
    }

    /// A changed name that is `path`, a link or folder on the way to it, or the place it
    /// leads to.
    fn on_the_way_to(&self, project: &Path, path: &Path) -> Option<&str> {
        way_to(path).iter().find_map(|step| {
            let inside = step.strip_prefix(project).ok()?;
            inside
                .ancestors()
                .filter_map(|step| self.0.get(&step.to_str()?.to_ascii_lowercase()))
                .map(String::as_str)
                .next()
        })
    }

    /// The changed names below the folder `path`, each with its form as it goes on from there.
    fn below(&self, project: &Path, path: &Path) -> Vec<(&str, &str)> {
        let folder = real(path);
        let Some(inside) = folder.strip_prefix(project).ok().and_then(Path::to_str) else {
            return Vec::new();
        };
        let start = match inside {
            "" => String::new(),
            inside => format!("{}/", inside.to_ascii_lowercase()),
        };
        self.0
            .range(start.clone()..)
            .map_while(|(form, name)| Some((form.strip_prefix(&start)?, name.as_str())))
            .collect()
    }
}

// ---------------------------------------------------------------------------- the comparison

/// Why hooks may not start.
struct Refused {
    /// Why none of the hooks folder may.
    all: Option<String>,
    /// Why this one of the hooks folder may not.
    by_name: BTreeMap<&'static str, String>,
    /// Why this one of the git config may not.
    configured: BTreeMap<Vec<u8>, String>,
}

const NO_RECORD: &str = "the run has no record of the project's hooks";
const LANDED: &str = "the landed commits change";
const AT_START: &str = "when the run was started";

impl Refused {
    /// Compare the hooks as they are `now` with those that were `recorded`.
    fn of(now: &Now, recorded: &Result<Hooks, String>, changed: &Result<Changed, String>) -> Self {
        let config = match changed {
            Ok(changed) => now
                .configs
                .iter()
                .find_map(|config| changed.on_the_way_to(&now.project, config))
                .map(|name| format!("{LANDED} {name}, which the git config of the project uses")),
            Err(why) => Some(why.clone()),
        };
        let all = config.clone().or_else(|| match recorded {
            Err(why) => Some(why.clone()),
            Ok(recorded) => refused_folder(now, &recorded.folder, changed),
        });
        let mut by_name = BTreeMap::new();
        if let (
            None,
            Ok(changed),
            Ok(Hooks {
                folder: Ok(was), ..
            }),
        ) = (&all, changed, recorded)
        {
            let own = |hook| refused_hook(now, was, changed, hook);
            for hook in HOOKS {
                let why = own(hook).or_else(|| {
                    now.names[hook]
                        .iter()
                        .find_map(|other| Some(format!("it names {other}: {}", own(other)?)))
                });
                by_name.extend(why.map(|why| (*hook, why)));
            }
        }
        Refused {
            all,
            by_name,
            configured: refused_config(now, recorded, changed, config),
        }
    }

    fn why(&self, hook: &str) -> Option<&String> {
        self.all.as_ref().or_else(|| self.by_name.get(hook))
    }
}

/// Why no hook of the hooks folder may start: it is not the folder that was recorded, or a
/// file beside the hooks, which any of them may use, is not the one that was.
fn refused_folder(
    now: &Now,
    was: &Result<Folder, String>,
    changed: &Result<Changed, String>,
) -> Option<String> {
    let (folder, was, changed) = match (&now.hooks.folder, was, changed) {
        (Ok(folder), Ok(was), Ok(changed)) => (folder, was, changed),
        (Err(why), _, _) => {
            return Some(format!("the project's hooks could not be read: {why}"));
        }
        (_, Err(why), _) => {
            return Some(format!(
                "the project's hooks were not known {AT_START}: {why}"
            ))
        }
        (_, _, Err(why)) => return Some(why.clone()),
    };
    if folder.path != was.path || folder.leads_to != was.leads_to {
        return Some(format!(
            "git takes hooks from another folder than {AT_START}"
        ));
    }
    let landed = |name: &str| format!("{LANDED} {name}");
    if let Some(name) = changed.on_the_way_to(&now.project, &now.at) {
        return Some(landed(name));
    }
    let nothing = Files::new();
    let sides = [
        (now.at.as_path(), &folder.files, &was.files),
        (
            now.above().unwrap_or(&now.at),
            folder.above.as_ref().unwrap_or(&nothing),
            was.above.as_ref().unwrap_or(&nothing),
        ),
    ];
    for (at, files, were) in sides {
        let beside: BTreeSet<&String> = files.keys().chain(were.keys()).collect();
        for name in beside.into_iter().filter(|name| !is_hook(name)) {
            if let Some(why) = difference(files.get(name), were.get(name)) {
                return Some(format!("{name} beside it {why}"));
            }
            if let Some(name) = changed.on_the_way_to(&now.project, &at.join(name)) {
                return Some(landed(name));
            }
        }
        let below = changed.below(&now.project, at);
        let is_beside = |(form, _): &&(&str, &str)| {
            let is_below = at != now.at && form.split('/').next() == Some(HUSKY_FOLDER);
            !is_hook(form) && !is_below
        };
        if let Some((_, name)) = below.iter().find(is_beside) {
            return Some(landed(name));
        }
    }
    None
}

/// Why the hook `hook` itself may not start.
fn refused_hook(now: &Now, was: &Folder, changed: &Changed, hook: &str) -> Option<String> {
    let folder = now.hooks.folder.as_ref().ok()?;
    let landed = |path: &Path| {
        let name = changed.on_the_way_to(&now.project, path)?;
        Some(format!("{LANDED} {name}"))
    };
    if let Some(why) = difference(folder.files.get(hook), was.files.get(hook)) {
        return Some(format!("it {why}"));
    }
    let above = now.above().zip(folder.above.as_ref());
    if let Some((at, files)) = above {
        let were = was.above.as_ref().and_then(|were| were.get(hook));
        if let Some(why) = difference(files.get(hook), were) {
            return Some(format!(
                "{} {why}",
                shown_path(&now.project, &at.join(hook))
            ));
        }
        if let Some(why) = landed(&at.join(hook)) {
            return Some(why);
        }
    }
    landed(&now.at.join(hook))
}

/// How a file differs from the one that was recorded.
fn difference(is: Option<&Option<File>>, was: Option<&Option<File>>) -> Option<String> {
    let is = is.and_then(Option::as_ref);
    let was = match was {
        Some(None) => {
            return Some(format!(
                "was an open finding of the planted-file check {AT_START}"
            ))
        }
        Some(Some(was)) => Some(was),
        None => None,
    };
    let why = match (is, was) {
        (None, None) => return None,
        (Some(_), None) => format!("was not there {AT_START}"),
        (None, Some(_)) => "is not there any more".to_owned(),
        (Some(is), Some(was)) if is.leads_to != was.leads_to => {
            format!("led to another place {AT_START}")
        }
        (Some(is), Some(was)) if is.sha256 != was.sha256 => {
            format!("had another content {AT_START}")
        }
        (Some(is), Some(was)) if is.executable != was.executable => {
            format!("had another executable bit {AT_START}")
        }
        _ => return None,
    };
    Some(why)
}

/// The hooks of the git config that may not start. `config` is why none of them may.
///
/// One that was recorded and is not in the config any more is among them: its name can be
/// that of an event, whose hooks a setting switched off.
fn refused_config(
    now: &Now,
    recorded: &Result<Hooks, String>,
    changed: &Result<Changed, String>,
    config: Option<String>,
) -> BTreeMap<Vec<u8>, String> {
    let nothing = BTreeMap::new();
    let is = now.hooks.configured.as_ref().unwrap_or(&nothing);
    let was = match recorded {
        Err(why) => Err(why.clone()),
        Ok(recorded) => recorded
            .configured
            .as_ref()
            .map_err(|why| format!("the project's hooks were not known {AT_START}: {why}")),
    };
    let before = was.as_ref().ok().copied().unwrap_or(&nothing);
    let names: BTreeSet<&String> = is.keys().chain(before.keys()).collect();
    let why = |name: &String| -> Option<String> {
        if let Some(why) = &config {
            return Some(why.clone());
        }
        let was = match &was {
            Err(why) => return Some(why.clone()),
            Ok(was) => was.get(name),
        };
        let (is, was) = match (is.get(name), was) {
            (Some(Ok(is)), Some(Ok(was))) => (is, was),
            (_, Some(Err(why))) => return Some(format!("it was not known {AT_START}: {why}")),
            (Some(Err(why)), Some(Ok(_))) => {
                return Some(format!("the files it names could not be read: {why}"))
            }
            (_, None) => return Some(format!("it was not there {AT_START}")),
            (None, Some(Ok(_))) => return Some("it is not there any more".to_owned()),
        };
        if is.settings != was.settings {
            return Some(format!("it had other settings {AT_START}"));
        }
        let files: BTreeSet<&String> = is.files.keys().chain(was.files.keys()).collect();
        for file in files {
            let plain = |files: &BTreeMap<String, Option<File>>| files.get(file).cloned().flatten();
            let (is, was) = (plain(&is.files), plain(&was.files));
            let why = difference(Some(&is), was.map(Some).as_ref());
            if let Some(why) = why {
                let path = shown_path(&now.project, Path::new(file));
                return Some(format!("{path}, which it names, {why}"));
            }
        }
        let changed = changed.as_ref().ok()?;
        now.commands[name].places.iter().find_map(|place| {
            let on_the_way = changed.on_the_way_to(&now.project, place);
            let is_folder = || real(place) != now.project;
            let below = || Some(changed.below(&now.project, place).first()?.1);
            let name = on_the_way.or_else(|| is_folder().then(below).flatten())?;
            Some(format!("{LANDED} {name}, which it names"))
        })
    };
    let mut refused: BTreeMap<Vec<u8>, String> = names
        .into_iter()
        .filter_map(|name| Some((name.clone().into_bytes(), why(name)?)))
        .collect();
    for name in &now.unreadable {
        refused.insert(name.clone(), "its name is not UTF-8".to_owned());
    }
    refused
}

fn is_hook(name: &str) -> bool {
    HOOKS.contains(&name)
}

/// `path` as a message shows it.
fn shown_path(project: &Path, path: &Path) -> String {
    path.strip_prefix(project)
        .unwrap_or(path)
        .display()
        .to_string()
}

// ------------------------------------------------------------------------------- starting git

/// The arguments that switch off the hooks `names` of the git config, for git and for every
/// git that one starts.
fn switched_off<'a>(names: impl Iterator<Item = &'a Vec<u8>>) -> Vec<OsString> {
    let mut args = Vec::new();
    for name in names {
        let key = [b"hook.", name.as_slice(), b".enabled"].concat();
        if name.contains(&b'=') {
            // `-c` ends the key at the first `=`. This takes the value of a variable every
            // git here has: `GIT_TERMINAL_PROMPT=0`, which is a `false`.
            let arg = [b"--config-env=", key.as_slice(), b"=GIT_TERMINAL_PROMPT"].concat();
            args.push(OsString::from_vec(arg));
        } else {
            args.push("-c".into());
            args.push(OsString::from_vec([key.as_slice(), b"=false"].concat()));
        }
    }
    args
}

/// The user's checkout `project`, when its git data is its own ([`own_project_data`]). A one-off
/// command asks directly before each git that writes there, and before the first one that
/// serves something from there.
pub(super) fn own_project(project: &Path) -> Result<OwnGitData, String> {
    let root = driver_root().ok_or("the data directory is unknown")?;
    own_project_data(&root, project)
}

/// Hardened git in `project` for the run `run_id`: [`push::git`], which starts no hook of the
/// hooks folder. It does not run unless the project's git data is its own, which is asked
/// directly before it. Of the hooks in the git config those start that are proved to be the
/// ones the project had when the run was started.
///
/// A driver run that is at work can still change an entry after the question. While one is or
/// may be, git can therefore write only in the git directories the answer named
/// ([`push::git_writing_only_in`]). It runs as always where `bwrap` does not work, and where
/// git writes elsewhere because of a link of the owner ([`OwnGitData::is_contained`]).
pub(super) fn git_for_run<S: AsRef<OsStr>>(
    project: &Path,
    run_id: &str,
    args: &[S],
    budget: Duration,
) -> GitRun {
    run_git(project, run_id, args, budget, true)
}

/// [`git_for_run`] for a git that writes nothing itself and is never kept from writing: a
/// `status` starts the owner's filters, and they may write where they like.
pub(super) fn status_for_run<S: AsRef<OsStr>>(
    project: &Path,
    run_id: &str,
    args: &[S],
    budget: Duration,
) -> GitRun {
    run_git(project, run_id, args, budget, false)
}

/// The body of both. `may_confine` says whether git may be kept from writing outside the
/// project's git directories.
fn run_git<S: AsRef<OsStr>>(
    project: &Path,
    run_id: &str,
    args: &[S],
    budget: Duration,
    may_confine: bool,
) -> GitRun {
    let real = match fs::canonicalize(project) {
        Ok(real) => real,
        Err(e) => return GitRun::not_run(&format!("could not read the project: {e}")),
    };
    let mut now = Now::empty(&real);
    now.hooks.configured = now.look_at_config();
    if let Err(why) = &now.hooks.configured {
        // An entry that leads elsewhere can be the reason. That answer has the way out.
        let why = own_project(project)
            .err()
            .unwrap_or_else(|| format!("the project's hooks could not be read: {why}"));
        return GitRun::not_run(&why);
    }
    let recorded = match project_dir_for(project) {
        Some(runs) => recorded(&runs.join(run_id)),
        None => Err(NO_RECORD.to_owned()),
    };
    let refused = refused_config(&now, &recorded, &Ok(Changed::default()), None);
    let mut full = settings();
    full.extend(switched_off(refused.keys()));
    full.extend(["-C".into(), project.into()]);
    full.extend(args.iter().map(|arg| arg.as_ref().to_owned()));
    let is_at_work = || driver_root().is_some_and(|root| live_beside(&root, &real, None).is_some());
    let confine = may_confine && is_at_work() && bwrap_works();
    // Nothing may come between this answer and git.
    match own_project(project) {
        Ok(own) if confine && own.is_contained => push::git_writing_only_in(&own, full, budget),
        Ok(_) => push::git(full, budget),
        Err(why) => GitRun::not_run(&why),
    }
}

/// What the fast-forward of the checkout runs with.
pub(super) struct ForMerge {
    /// Arguments of git before the command: its settings, and what switches off the hooks that
    /// may not start.
    pub args: Vec<OsString>,
    /// The hooks that are there and do not start, each with the reason.
    pub not_run: Vec<String>,
    /// The folder git takes hooks from instead of the project's.
    scripts: Option<tempfile::TempDir>,
}

impl ForMerge {
    /// Compare the hooks of `project` with those recorded in `run_dir`, right before the
    /// branch goes from `tip` to `new`. An error when git cannot say which hooks its config
    /// has: they could not be switched off.
    pub(super) fn prepare(
        project: &Path,
        run_dir: &Path,
        tip: &str,
        new: &str,
    ) -> Result<ForMerge, String> {
        let project = fs::canonicalize(project).map_err(|e| format!("project: {e}"))?;
        let now = Now::look(&project);
        if let Err(why) = &now.hooks.configured {
            return Err(format!("the project's hooks could not be read: {why}"));
        }
        let recorded = recorded(run_dir);
        let changed = Changed::between(&project, tip, new);
        let mut refused = Refused::of(&now, &recorded, &changed);
        let mut args = settings();
        args.extend(switched_off(refused.configured.keys()));
        let mut scripts = None;
        if refused.all.is_some() || !refused.by_name.is_empty() {
            let folder = match now.scripts(&refused, run_dir) {
                Ok(folder) => scripts.insert(folder).path().as_os_str().to_owned(),
                Err(e) => {
                    let why = format!("the scripts that start the hooks: {e}");
                    refused.all.get_or_insert(why);
                    "/dev/null".into()
                }
            };
            let mut hooks_path = OsString::from("core.hooksPath=");
            hooks_path.push(folder);
            args.extend(["-c".into(), hooks_path]);
        }
        Ok(ForMerge {
            args,
            not_run: now.not_run(&refused, recorded.ok().as_ref(), changed.ok().as_ref()),
            scripts,
        })
    }

    /// git is still at work: leave it the folder it takes hooks from. Returns the hooks that do
    /// not run.
    pub(super) fn keep(self) -> Vec<String> {
        if let Some(scripts) = self.scripts {
            let _ = scripts.keep();
        }
        self.not_run
    }
}

impl Now {
    fn empty(project: &Path) -> Now {
        Now {
            project: project.to_path_buf(),
            hooks: Hooks {
                version: VERSION,
                folder: Err(String::new()),
                configured: Err(String::new()),
            },
            at: PathBuf::new(),
            names: BTreeMap::new(),
            configs: Vec::new(),
            commands: BTreeMap::new(),
            unreadable: BTreeSet::new(),
        }
    }

    fn file(&self, hook: &str) -> Option<&File> {
        self.hooks.folder.as_ref().ok()?.files.get(hook)?.as_ref()
    }

    /// A folder in `run_dir` with a script for every hook that may start. The script becomes
    /// the hook, which so has its own path as its name.
    fn scripts(&self, refused: &Refused, run_dir: &Path) -> io::Result<tempfile::TempDir> {
        let folder = tempfile::Builder::new()
            .prefix(SCRIPTS_PREFIX)
            .tempdir_in(run_dir)?;
        for hook in HOOKS {
            let starts = self.file(hook).is_some_and(|file| file.executable);
            if !starts || refused.why(hook).is_some() {
                continue;
            }
            let path = self.at.join(hook);
            let mut script = b"#!/bin/sh\nexec '".to_vec();
            for byte in path.as_os_str().as_bytes() {
                match byte {
                    b'\'' => script.extend(b"'\\''"),
                    byte => script.push(*byte),
                }
            }
            script.extend(b"' \"$@\"\n");
            let at = folder.path().join(hook);
            fs::File::create_new(&at)?.write_all(&script)?;
            fs::set_permissions(&at, fs::Permissions::from_mode(0o700))?;
        }
        Ok(folder)
    }

    /// The hooks a fast-forward starts that are there, or that it brings, and that do not
    /// start.
    fn not_run(
        &self,
        refused: &Refused,
        recorded: Option<&Hooks>,
        changed: Option<&Changed>,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let was = recorded.and_then(|recorded| recorded.folder.as_ref().ok());
        let is_other_folder = was.is_some_and(|was| was.path != path_key(&self.at));
        // git did not name the hooks folder.
        let is_unknown = self.at.as_os_str().is_empty();
        if let (true, Some(why)) = (is_unknown, &refused.all) {
            lines.push(line("any of the hooks folder", why));
        }
        for hook in OF_A_FAST_FORWARD.iter().filter(|_| !is_unknown) {
            let Some(why) = refused.why(hook) else {
                continue;
            };
            let path = self.at.join(hook);
            let is = fs::metadata(&path).ok().filter(fs::Metadata::is_file);
            let ran_before = was
                .and_then(|was| was.files.get(*hook)?.as_ref())
                .is_some_and(|file| file.executable);
            let is_brought = changed
                .is_some_and(|changed| changed.on_the_way_to(&self.project, &path).is_some());
            let is_executable = |meta: &fs::Metadata| meta.permissions().mode() & 0o111 != 0;
            if is.as_ref().is_some_and(is_executable)
                || is_brought
                || ran_before && (is.is_some() || is_other_folder)
            {
                lines.push(line(hook, why));
            }
        }
        for (name, why) in &refused.configured {
            let command = std::str::from_utf8(name)
                .ok()
                .map(|name| self.commands.get(name));
            let starts = match command {
                // Its settings could not be read.
                None => true,
                Some(None) => false,
                Some(Some(command)) => {
                    let events = &command.events;
                    let is_one = |event: &String| OF_A_FAST_FORWARD.contains(&event.as_str());
                    !command.is_off && events.iter().any(is_one)
                }
            };
            if starts || self.unreadable.contains(name) {
                lines.push(line(&format!("{} (git config)", text(name)), why));
            }
        }
        lines
    }
}

fn line(name: &str, why: &str) -> String {
    format!(
        "{}: {}",
        clean_text(name, MAX_SHOWN),
        clean_text(why, MAX_SHOWN)
    )
}

/// Every reason that comes from the planted-file check has these words, also in the records
/// of runs that are already there. [`message`] looks for them.
const OF_THE_CHECK: &str = "the planted-file";

/// How the owner accepts what the check has open.
const HOW_TO_ACCEPT: &str = "a driver run may have left this behind; after you looked at it, \
    accept it with `gsd-meta-manager driver push <alias> <run-id> --ack-planted`, with any \
    finished driver run of the project; it counts for one-off runs that are started afterwards";

/// The lines a landing's message has about the hooks that did not run.
pub(super) fn message(not_run: &[String]) -> Vec<String> {
    let mut lines: Vec<String> = not_run
        .iter()
        .map(|hook| format!("a hook of the project did not run: {hook}"))
        .collect();
    if !lines.is_empty() {
        lines.push("look at it first if you want to run it yourself".to_owned());
    }
    if not_run.iter().any(|hook| hook.contains(OF_THE_CHECK)) {
        lines.push(HOW_TO_ACCEPT.to_owned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::land::{merge, LandOptions};
    use super::super::testing::{self, World, RUN};
    use super::*;
    use crate::launcher::push::planted::across_runs;
    use std::os::unix::fs::symlink;

    /// Where the hooks of a test say that they ran.
    fn ran_in(world: &World) -> PathBuf {
        world.root.path().join("ran")
    }

    /// The hooks that ran.
    fn ran(world: &World) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(ran_in(world))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Shell text that notes that `name` ran.
    fn notes(world: &World, name: &str) -> String {
        let folder = ran_in(world);
        fs::create_dir_all(&folder).unwrap();
        format!("echo \"$0 $*\" >>'{}/{name}'", folder.display())
    }

    fn script(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
        mode(path, 0o755);
    }

    fn mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Make `hook` in `folder` a script that notes that it ran, with the help of a file beside
    /// it.
    fn hook(world: &World, folder: &Path, hook: &str) {
        let helper = "note() { echo \"$1\" >>\"$2\"; }\n";
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("helper"), helper).unwrap();
        let ran = ran_in(world);
        fs::create_dir_all(&ran).unwrap();
        let text = format!(
            ". \"$(dirname \"$0\")/helper\"\nnote \"$0 $*\" '{}/{hook}'",
            ran.display()
        );
        script(&folder.join(hook), &text);
    }

    fn config(world: &World, key: &str, value: &str) {
        testing::git(&world.project, &["config", key, value]);
    }

    /// The owner commits everything in his checkout.
    fn commit_all(world: &World) {
        testing::commit(&world.project, "owner.txt", "the owner's\n");
    }

    const FOLDER: &str = ".githooks";

    /// `post-merge` and `reference-transaction` in a folder of the project that git tracks.
    fn tracked(world: &World) {
        let folder = world.project.join(FOLDER);
        hook(world, &folder, "post-merge");
        hook(world, &folder, "reference-transaction");
        commit_all(world);
        config(world, "core.hooksPath", FOLDER);
    }

    /// The same two in `.git/hooks`.
    fn plain(world: &World) {
        let folder = world.project.join(".git/hooks");
        hook(world, &folder, "post-merge");
        hook(world, &folder, "reference-transaction");
    }

    /// Husky's layout: git starts the hooks in `_`, which run the project's.
    fn husky(world: &World) {
        let folder = world.project.join(".husky");
        let start = ". \"$(dirname \"$0\")/h\"";
        for hook in ["post-merge", "post-checkout"] {
            script(&folder.join("_").join(hook), start);
        }
        let h = "s=\"$(dirname \"$(dirname \"$0\")\")/$(basename \"$0\")\"\n\
                 [ ! -f \"$s\" ] || sh -e \"$s\" \"$@\"\n";
        fs::write(folder.join("_/h"), h).unwrap();
        fs::write(folder.join("_/.gitignore"), "*\n").unwrap();
        fs::write(folder.join("post-merge"), notes(world, "post-merge")).unwrap();
        commit_all(world);
        config(world, "core.hooksPath", ".husky/_");
    }

    type Step = fn(&World);
    type Work = fn(&Path);

    fn nothing(_: &World) {}

    fn some_work(work: &Path) {
        testing::commit(work, "agent.txt", "agent\n");
    }

    /// What a landing came to.
    struct Landed {
        world: World,
        said: String,
        not_run: Vec<String>,
    }

    impl Landed {
        /// Whether `hook` did not run and the message and the record say why.
        fn names(&self, hook: &str, why: &str) -> bool {
            let is_it = |line: &&String| line.starts_with(hook) && line.contains(why);
            self.not_run
                .iter()
                .find(is_it)
                .is_some_and(|line| self.said.contains(line.as_str()))
        }
    }

    /// A project with the hooks `before` makes, a run that does `work`, what `meanwhile` does
    /// to the project, and the landing.
    fn land(before: Step, work: Work, meanwhile: Step, diverged: bool) -> Landed {
        let world = World::new();
        before(&world);
        work(&world.dead_run(RUN));
        world.finish(RUN);
        meanwhile(&world);
        if diverged {
            testing::commit(&world.project, "x.txt", "the owner's\n");
        }
        land_now(world)
    }

    fn land_now(world: World) -> Landed {
        let _ = fs::remove_dir_all(ran_in(&world));
        fs::create_dir_all(ran_in(&world)).unwrap();
        let opts = LandOptions::new(Vec::new());
        let said = merge(&world.project, RUN, &opts).expect("the landing goes on");
        let record = world.record(RUN);
        assert_eq!(record.landed.len(), 1, "{said}");
        assert!(testing::git(&world.project, &["status", "--porcelain"]).is_empty());
        let contains = ["merge-base", "--is-ancestor", &record.head.unwrap(), "HEAD"];
        testing::git(&world.project, &contains);
        let left = fs::read_dir(world.dir(RUN)).unwrap().flatten();
        let is_folder = |name: OsString| name.to_string_lossy().starts_with(SCRIPTS_PREFIX);
        assert!(!left.map(|entry| entry.file_name()).any(is_folder));
        Landed {
            not_run: record.landed[0].hooks_not_run.clone(),
            world,
            said,
        }
    }

    const BOTH: &[&str] = &["post-merge", "reference-transaction"];
    const OTHER: &[&str] = &["reference-transaction"];

    #[test]
    fn a_landing_runs_the_hooks_the_project_had_when_the_run_was_started() {
        let relative: Step = tracked;
        let absolute: Step = |world| {
            let folder = world.root.path().join("the owner's hooks");
            hook(world, &folder, "post-merge");
            hook(world, &folder, "reference-transaction");
            config(world, "core.hooksPath", folder.to_str().unwrap());
        };
        let link: Step = |world| {
            plain(world);
            let hook = world.project.join(".git/hooks/post-merge");
            fs::create_dir(world.project.join("scripts")).unwrap();
            fs::rename(&hook, world.project.join("scripts/merged.sh")).unwrap();
            symlink("../../scripts/merged.sh", &hook).unwrap();
            commit_all(world);
        };
        for (case, before, wanted) in [
            (".git/hooks", plain as Step, BOTH),
            ("a relative core.hooksPath", relative, BOTH),
            ("an absolute core.hooksPath", absolute, BOTH),
            ("a hook that is a link", link, BOTH),
            ("husky", husky, &["post-merge"]),
        ] {
            for diverged in [false, true] {
                let case = format!("{case}, diverged {diverged}");
                let landed = land(before, some_work, nothing, diverged);
                assert_eq!(ran(&landed.world), wanted, "{case}: {}", landed.said);
                assert!(landed.not_run.is_empty(), "{case}: {:?}", landed.not_run);
                assert!(!landed.said.contains("did not run"), "{}", landed.said);
            }
        }
    }

    #[test]
    fn a_hook_that_is_not_the_one_from_the_start_of_the_run_does_not_run() {
        fn post_merge(world: &World) -> PathBuf {
            world.project.join(".git/hooks/post-merge")
        }
        let only_the_other: Step = |world| {
            plain(world);
            fs::remove_file(post_merge(world)).unwrap();
        };
        let not_executable: Step = |world| {
            plain(world);
            mode(&post_merge(world), 0o644);
        };
        let new: Step = |world| hook(world, &world.project.join(".git/hooks"), "post-merge");
        let content: Step = |world| {
            let text = fs::read_to_string(post_merge(world)).unwrap();
            fs::write(post_merge(world), format!("{text}true\n")).unwrap();
        };
        let bit: Step = |world| mode(&post_merge(world), 0o755);
        let place: Step = |world| {
            let elsewhere = world.root.path().join("post-merge");
            fs::rename(post_merge(world), &elsewhere).unwrap();
            symlink(elsewhere, post_merge(world)).unwrap();
        };
        let helper: Step = |world| {
            let helper = world.project.join(".git/hooks/helper");
            let text = fs::read_to_string(&helper).unwrap();
            fs::write(helper, format!("{text}true\n")).unwrap();
        };
        let beside: Step = |world| {
            fs::write(world.project.join(".git/hooks/more"), "true\n").unwrap();
        };
        let folder: Step = |world| {
            let folder = world.root.path().join("other");
            hook(world, &folder, "post-merge");
            config(world, "core.hooksPath", folder.to_str().unwrap());
        };
        let tracked_content: Step = |world| {
            script(
                &world.project.join(FOLDER).join("post-merge"),
                &notes(world, "post-merge"),
            );
            commit_all(world);
        };
        let of_husky: Step = |world| {
            let own = world.project.join(".husky/post-merge");
            fs::write(own, format!("{}\ntrue", notes(world, "post-merge"))).unwrap();
            commit_all(world);
        };
        for (case, before, meanwhile, why, wanted) in [
            ("new", only_the_other, new, "was not there", OTHER),
            ("content", plain, content, "another content", OTHER),
            ("bit", not_executable, bit, "another executable bit", OTHER),
            ("place", plain, place, "led to another place", OTHER),
            (
                "helper",
                plain,
                helper,
                "helper beside it had another content",
                &[],
            ),
            (
                "a new helper",
                plain,
                beside,
                "more beside it was not there",
                &[],
            ),
            ("folder", plain, folder, "another folder", &[]),
            (
                "tracked",
                tracked,
                tracked_content,
                "another content",
                OTHER,
            ),
            (
                "husky",
                husky,
                of_husky,
                ".husky/post-merge had another content",
                &[],
            ),
        ] {
            for diverged in [false, true] {
                let case = format!("{case}, diverged {diverged}");
                let landed = land(before, some_work, meanwhile, diverged);
                assert_eq!(ran(&landed.world), wanted, "{case}: {}", landed.said);
                assert!(landed.names("post-merge", why), "{case}: {}", landed.said);
                assert!(landed.said.contains("look at it first"), "{}", landed.said);
            }
        }
    }

    #[test]
    fn a_hook_the_landed_commits_touch_does_not_run_at_that_landing() {
        let only_the_other: Step = |world| {
            tracked(world);
            fs::remove_file(world.project.join(FOLDER).join("post-merge")).unwrap();
            commit_all(world);
        };
        fn add_to(work: &Path, name: &str) {
            let ran = work.ancestors().nth(4).unwrap().join("ran/post-merge");
            script(&work.join(name), &format!("echo >>'{}'", ran.display()));
            testing::commit(work, "agent.txt", "agent\n");
        }
        let add_or_change: Work = |work| add_to(work, ".githooks/post-merge");
        let remove: Work = |work| {
            testing::git(work, &["rm", "-q", ".githooks/post-merge"]);
            some_work(work);
        };
        let other_case: Work = |work| add_to(work, ".githooks/Post-Merge");
        let helper: Work = |work| {
            testing::commit(work, ".githooks/helper", "note() { :; }\n");
        };
        let new_helper: Work = |work| {
            testing::commit(work, ".githooks/lib/more", "true\n");
        };
        // The hook leads through a folder that is a link to a script elsewhere.
        let links: Step = |world| {
            let project = &world.project;
            hook(world, &project.join("ci/hooks"), "post-merge");
            fs::rename(
                project.join("ci/hooks/post-merge"),
                project.join("ci/merged"),
            )
            .unwrap();
            symlink("../merged", project.join("ci/hooks/post-merge")).unwrap();
            symlink("ci/hooks", project.join("active")).unwrap();
            commit_all(world);
            config(world, "core.hooksPath", "active");
        };
        let behind_the_link: Work = |work| add_to(work, "ci/merged");
        let the_folder_link: Work = |work| {
            fs::remove_file(work.join("active")).unwrap();
            add_to(work, "active/post-merge");
        };
        // A file of the project that its git config includes.
        let included: Step = |world| {
            tracked(world);
            testing::commit(
                &world.project,
                "shared.gitconfig",
                "[alias]\n\tst = status\n",
            );
            config(world, "include.path", "../shared.gitconfig");
        };
        let the_included: Work = |work| {
            testing::commit(work, "shared.gitconfig", "[core]\n\thooksPath = agent\n");
        };
        let of_husky: Work = |work| add_to(work, ".husky/post-merge");
        for (case, before, work, name, wanted) in [
            (
                "adds",
                only_the_other,
                add_or_change,
                ".githooks/post-merge",
                OTHER,
            ),
            (
                "changes",
                tracked,
                add_or_change,
                ".githooks/post-merge",
                OTHER,
            ),
            ("removes", tracked, remove, ".githooks/post-merge", OTHER),
            (
                "another case",
                tracked,
                other_case,
                ".githooks/Post-Merge",
                OTHER,
            ),
            ("helper", tracked, helper, ".githooks/helper", &[]),
            ("new helper", tracked, new_helper, ".githooks/lib/more", &[]),
            ("behind a link", links, behind_the_link, "ci/merged", &[]),
            ("folder link", links, the_folder_link, "active", &[]),
            (
                "included config",
                included,
                the_included,
                "shared.gitconfig",
                &[],
            ),
            ("husky", husky as Step, of_husky, ".husky/post-merge", &[]),
        ] {
            for diverged in [false, true] {
                let case = format!("{case}, diverged {diverged}");
                let landed = land(before, work, nothing, diverged);
                assert_eq!(ran(&landed.world), wanted, "{case}: {}", landed.said);
                let why = format!("the landed commits change {name}");
                assert!(landed.names("post-merge", &why), "{case}: {}", landed.said);
            }
        }
    }

    #[test]
    fn a_hook_that_names_a_hook_that_may_not_run_does_not_run() {
        let calls: Step = |world| {
            plain(world);
            let folder = world.project.join(".git/hooks");
            script(&folder.join("post-checkout"), "true");
            let text = notes(world, "post-merge");
            let text = format!("{text}\n\"$(dirname \"$0\")/post-checkout\"");
            script(&folder.join("post-merge"), &text);
        };
        let other: Step = |world| {
            script(&world.project.join(".git/hooks/post-checkout"), "false");
        };
        let landed = land(calls, some_work, other, false);
        assert_eq!(ran(&landed.world), OTHER, "{}", landed.said);
        assert!(landed.names("post-merge", "it names post-checkout"));
    }

    /// While one hook may not run, the others start by their own path, with their arguments,
    /// and git that they start takes the same hooks.
    #[test]
    fn the_other_hooks_run_as_themselves() {
        let before: Step = |world| {
            let folder = world.root.path().join("the owner's $hooks");
            hook(world, &folder, "post-merge");
            hook(world, &folder, "post-checkout");
            let path = folder.join("post-merge");
            let text = fs::read_to_string(&path).unwrap();
            let starts = "git checkout -q HEAD -- a.txt\ngit update-ref refs/noted HEAD\n";
            fs::write(&path, format!("{text}{starts}")).unwrap();
            config(world, "core.hooksPath", folder.to_str().unwrap());
        };
        let new: Step = |world| {
            let folder = world.root.path().join("the owner's $hooks");
            let new = "reference-transaction";
            script(&folder.join(new), &notes(world, new));
        };
        let landed = land(before, some_work, new, false);
        let world = &landed.world;
        testing::git(&world.project, &["rev-parse", "--verify", "refs/noted"]);
        assert_eq!(
            ran(world),
            ["post-checkout", "post-merge"],
            "{}",
            landed.said
        );
        assert!(landed.names("reference-transaction", "was not there"));
        let noted = fs::read_to_string(ran_in(world).join("post-merge")).unwrap();
        let path = world.root.path().join("the owner's $hooks/post-merge");
        assert_eq!(noted, format!("{} 0\n", path.display()));
        assert_eq!(landed.not_run.len(), 1, "{:?}", landed.not_run);
    }

    /// The project's folder in the driver root, once a driver run was launched.
    fn known_in(world: &World) -> PathBuf {
        fs::read_dir(world.driver_root())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.join("drv").is_dir())
            .unwrap()
    }

    #[test]
    fn a_hook_with_an_open_finding_is_not_recorded_as_the_projects() {
        let other_hook: Step = |world| {
            let path = world.project.join(".git/hooks/post-merge");
            script(&path, &notes(world, "post-merge"));
        };
        let other_config: Step = |world| config(world, "alias.st", "!git status");
        let unusable: Step = |world| {
            fs::write(known_in(world).join(across_runs::RECORD_FILE), "{").unwrap();
        };
        // The launch finds a folder in the place of the record, which is gone afterwards.
        let not_written: Step = |world| {
            let record = known_in(world).join(across_runs::RECORD_FILE);
            fs::remove_file(&record).unwrap();
            fs::create_dir_all(record.join("x")).unwrap();
            let begun = across_runs::begin(&world.driver_root(), &world.project, "drv");
            assert!(begun.unusable.is_some());
            fs::remove_dir_all(record).unwrap();
        };
        let read_only: Step = |world| mode(&known_in(world), 0o500);
        for (case, left, why, wanted) in [
            ("nothing", nothing as Step, "", BOTH),
            ("a hook", other_hook, "an open finding", OTHER),
            (
                "a config",
                other_config,
                "an open finding for a git config",
                &[],
            ),
            ("the record", unusable, "could not be used", &[]),
            ("a launch", not_written, "could not be used", &[]),
            ("the folder", read_only, "could not be used", &[]),
        ] {
            for is_compared in [true, false] {
                let case = format!("{case}, compared {is_compared}");
                let world = World::new();
                plain(&world);
                let (root, project) = (world.driver_root(), world.project.clone());
                across_runs::begin(&root, &project, "drv");
                left(&world);
                let known = known_in(&world);
                if case.starts_with("the folder") && tempfile::tempfile_in(&known).is_ok() {
                    continue; // The superuser writes there all the same.
                }
                if is_compared && !why.contains("could not") {
                    across_runs::settle(&root, &project, "drv").unwrap();
                }
                world.finished_run(RUN);
                mode(&known, 0o700);
                let landed = land_now(world);
                assert_eq!(ran(&landed.world), wanted, "{case}: {}", landed.said);
                let has_reason = !why.is_empty();
                let is_said = landed.names("post-merge", why);
                assert_eq!(is_said, has_reason, "{case}: {}", landed.said);
                let how = landed.said.matches("--ack-planted").count();
                assert_eq!(how, usize::from(has_reason), "{case}: {}", landed.said);
            }
        }
    }

    #[test]
    fn a_hook_a_driver_run_left_runs_after_it_was_accepted() {
        let world = World::new();
        plain(&world);
        let (root, project) = (world.driver_root(), world.project.clone());
        across_runs::begin(&root, &project, "drv");
        let left = project.join(".git/hooks/post-merge");
        script(&left, &notes(&world, "post-merge"));
        across_runs::settle(&root, &project, "drv").unwrap();
        // Two runs that start before the acceptance and one that starts after it.
        let runs = [RUN, "oneoff-20260102-100000", "oneoff-20260103-100000"];
        let start = |run: &str| {
            testing::commit(&world.dead_run(run), &format!("{run}.txt"), "x\n");
            world.finish(run);
        };
        start(runs[0]);
        start(runs[1]);
        for (n, run) in runs.iter().enumerate() {
            if n == 1 {
                let accepted = across_runs::accept(&root, &project, "drv").unwrap();
                assert_eq!(accepted.len(), 1, "{accepted:?}");
                start(runs[2]);
            }
            let _ = fs::remove_dir_all(ran_in(&world));
            fs::create_dir_all(ran_in(&world)).unwrap();
            let said = merge(&project, run, &LandOptions::new(Vec::new())).expect("landed");
            let wanted = if n == 2 { BOTH } else { OTHER };
            assert_eq!(ran(&world), wanted, "{run}: {said}");
            assert_eq!(said.contains("--ack-planted"), n != 2, "{said}");
        }
    }

    #[test]
    fn a_message_says_how_to_accept_only_what_the_check_has_open() {
        let of_the_check = [
            "post-merge (was an open finding of the planted-file check)",
            "post-commit (the planted-file record could not be used: x)",
        ]
        .map(str::to_owned);
        let lines = message(&of_the_check);
        let how = |lines: &[String]| {
            let is_how = |line: &&String| line.contains("--ack-planted");
            lines.iter().filter(is_how).count()
        };
        assert_eq!(how(&lines), 1, "{lines:?}");
        assert_eq!(how(&message(&["post-merge (was not there)".to_owned()])), 0);
        assert!(message(&[]).is_empty());
    }

    #[test]
    fn without_a_usable_record_no_hook_runs() {
        let missing: Step = |world| fs::remove_file(world.dir(RUN).join(RECORD_FILE)).unwrap();
        let broken: Step = |world| fs::write(world.dir(RUN).join(RECORD_FILE), "{").unwrap();
        let newer: Step = |world| {
            let path = world.dir(RUN).join(RECORD_FILE);
            let text = fs::read_to_string(&path).unwrap();
            fs::write(path, text.replacen("\"version\":1", "\"version\":2", 1)).unwrap();
        };
        for (case, meanwhile, why) in [
            ("missing", missing, "has no record of the project's hooks"),
            ("broken", broken, "could not be read"),
            ("newer", newer, "has an unknown version"),
        ] {
            let landed = land(plain, some_work, meanwhile, false);
            assert!(ran(&landed.world).is_empty(), "{case}: {}", landed.said);
            for hook in BOTH {
                assert!(landed.names(hook, why), "{case}: {}", landed.said);
            }
            // A project without hooks has nothing to say about them.
            let landed = land(nothing, some_work, meanwhile, false);
            assert!(landed.not_run.is_empty(), "{case}: {}", landed.said);
        }
    }

    #[test]
    fn too_many_files_beside_the_hooks_are_not_known() {
        let many: Step = |world| {
            plain(world);
            let folder = world.project.join(".git/hooks/lib");
            fs::create_dir(&folder).unwrap();
            for n in 0..=MAX_FILES {
                fs::write(folder.join(n.to_string()), "").unwrap();
            }
        };
        let landed = land(many, some_work, nothing, false);
        assert!(ran(&landed.world).is_empty(), "{}", landed.said);
        let why = "too many or too large files";
        assert!(landed.names("post-merge", why), "{}", landed.said);
    }

    #[test]
    fn a_slimmed_run_keeps_the_hook_record_and_lands_by_it() {
        let changes: Step = |world| {
            let path = world.project.join(".git/hooks/post-merge");
            script(&path, &notes(world, "post-merge"));
        };
        for (meanwhile, wanted) in [(nothing as Step, BOTH), (changes, OTHER)] {
            let world = World::new();
            plain(&world);
            let work = world.dead_run(RUN);
            some_work(&work);
            super::super::recycle::recycle_project(&world.project);
            assert!(!work.exists(), "the clone went");
            assert!(world.dir(RUN).join(RECORD_FILE).exists());
            meanwhile(&world);
            let landed = land_now(world);
            assert_eq!(ran(&landed.world), wanted, "{}", landed.said);
        }
    }

    #[test]
    fn a_landing_that_only_moves_a_ref_runs_no_hook() {
        let world = World::new();
        plain(&world);
        world.finished_run(RUN);
        testing::git(&world.project, &["switch", "-q", "-c", "elsewhere"]);
        let said = merge(&world.project, RUN, &LandOptions::new(Vec::new())).unwrap();
        assert!(said.contains("is not checked out"), "{said}");
        assert!(ran(&world).is_empty(), "{said}");
    }

    /// Whether the git of this machine starts hooks that its config defines.
    fn starts_configured_hooks() -> bool {
        let version = testing::git(Path::new("/"), &["version"]);
        let number = version.split_whitespace().nth(2).unwrap();
        let mut parts = number.split('.').map(|part| part.parse::<u32>().unwrap());
        (parts.next().unwrap(), parts.next().unwrap()) >= (2, 54)
    }

    /// Define a hook for `event` in the git config, with a script of the project.
    fn configure(world: &World, name: &str, event: &str) {
        let path = world.project.join(format!("scripts/{event}.sh"));
        script(&path, &notes(world, name));
        commit_all(world);
        let command = format!("sh scripts/{event}.sh \"$@\" >/dev/null");
        config(world, &format!("hook.{name}.event"), event);
        config(world, &format!("hook.{name}.command"), &command);
    }

    #[test]
    fn a_hook_of_the_git_config_runs_when_the_project_had_it_at_the_start_of_the_run() {
        let own: Step = |world| configure(world, "own", "post-merge");
        let new: Step = |world| configure(world, "new.one", "post-merge");
        let command: Step = |world| {
            let text = "sh scripts/post-merge.sh; true";
            config(world, "hook.own.command", text);
        };
        let file: Step = |world| {
            let path = world.project.join("scripts/post-merge.sh");
            script(&path, &format!("{}\ntrue", notes(world, "own")));
            commit_all(world);
        };
        let off: Step = |world| {
            own_and_off(world);
        };
        fn own_and_off(world: &World) {
            configure(world, "own", "post-merge");
            config(world, "hook.own.enabled", "false");
        }
        let on: Step = |world| config(world, "hook.own.enabled", "true");
        let the_file: Work = |work| {
            testing::commit(work, "scripts/post-merge.sh", "exit 0\n");
        };
        for (case, before, work, meanwhile, name, why) in [
            ("unchanged", own, some_work as Work, nothing as Step, "", ""),
            ("new", nothing, some_work, new, "new.one", "was not there"),
            ("command", own, some_work, command, "own", "other settings"),
            ("switched on", off, some_work, on, "own", "other settings"),
            ("file", own, some_work, file, "own", "had another content"),
            (
                "landed",
                own,
                the_file,
                nothing,
                "own",
                "the landed commits change",
            ),
        ] {
            for diverged in [false, true] {
                let case = format!("{case}, diverged {diverged}");
                let landed = land(before, work, meanwhile, diverged);
                let is_its_own = why.is_empty() && starts_configured_hooks();
                let wanted: &[&str] = if is_its_own { &["own"] } else { &[] };
                assert_eq!(ran(&landed.world), wanted, "{case}: {}", landed.said);
                if why.is_empty() {
                    assert!(landed.not_run.is_empty(), "{case}: {}", landed.said);
                } else {
                    let name = format!("{name} (git config): ");
                    assert!(landed.names(&name, why), "{case}: {}", landed.said);
                }
            }
        }
    }

    /// Everything the launcher itself does in the project for a run, from the end of its
    /// session to its landing.
    #[test]
    fn the_launchers_own_git_starts_only_the_recorded_hooks_of_the_git_config() {
        for diverged in [false, true] {
            for elsewhere in [false, true] {
                let case = format!("diverged {diverged}, elsewhere {elsewhere}");
                let world = World::new();
                configure(&world, "own", "reference-transaction");
                let work = world.dead_run(RUN);
                some_work(&work);
                if diverged {
                    testing::commit(&world.project, "x.txt", "the owner's\n");
                }
                if elsewhere {
                    testing::git(&world.project, &["switch", "-q", "-c", "elsewhere"]);
                }
                let folder = ran_in(&world);
                let command = |name: &str| format!("echo >>'{}/{name}'", folder.display());
                for event in ["reference-transaction", "post-index-change", "post-merge"] {
                    for name in ["new", "a=b", "x y.z"] {
                        let name = format!("{name}-{event}");
                        config(&world, &format!("hook.{name}.command"), &command("new"));
                        let add = ["config", "--add", &format!("hook.{name}.event"), event];
                        testing::git(&world.project, &add);
                    }
                }
                let clear = || {
                    let _ = fs::remove_dir_all(&folder);
                    fs::create_dir_all(&folder).unwrap();
                };
                let wanted: &[&str] = if starts_configured_hooks() {
                    &["own"]
                } else {
                    &[]
                };
                clear();
                world.finish(RUN);
                assert_eq!(ran(&world), wanted, "{case}: the end of the run");
                clear();
                let said = merge(&world.project, RUN, &LandOptions::new(Vec::new()));
                assert_eq!(ran(&world), wanted, "{case}: {said:?}");
                assert!(said.is_ok(), "{case}: {said:?}");
                assert_eq!(world.tracked(RUN), None, "{case}");
            }
        }
    }

    #[test]
    fn a_hook_of_the_git_config_is_switched_off_by_its_name() {
        let names: [&[u8]; 4] = [b"plain", b"x y.z", b"a=b", b"\xff"];
        let names: Vec<Vec<u8>> = names.iter().map(|name| name.to_vec()).collect();
        let args = switched_off(names.iter());
        let args: Vec<&[u8]> = args.iter().map(|arg| arg.as_bytes()).collect();
        let wanted: [&[u8]; 7] = [
            b"-c",
            b"hook.plain.enabled=false",
            b"-c",
            b"hook.x y.z.enabled=false",
            b"--config-env=hook.a=b.enabled=GIT_TERMINAL_PROMPT",
            b"-c",
            b"hook.\xff.enabled=false",
        ];
        assert_eq!(args, wanted);
        assert!(is_false(MERGE_ENV[0].1.as_bytes()));
    }

    #[test]
    fn the_words_of_a_command_are_the_files_it_may_use() {
        let words = |command| words_of(command).join(" ");
        assert_eq!(words("sh './a b/c.sh' \"$@\""), "sh ./a b/c.sh @");
        assert_eq!(words("X=lib/x . \"$HOME/y\";z"), "X lib/x HOME/y z");
        // What the hook writes is not what it runs.
        assert_eq!(words("run >>\"$PWD/log\" 2>&1 <in"), "run 2 in");
        assert_eq!(words("run >(tee log)"), "run tee log");

        let dir = tempfile::tempdir().unwrap();
        let project = fs::canonicalize(dir.path()).unwrap();
        testing::put(&project, "scripts/a.sh", "");
        testing::put(&project, "test/b", "");
        let places = |command: &str| -> Vec<String> {
            let is_there = |place: &PathBuf| place.exists();
            let places = places_of(&project, &words_of(command));
            let places = places.iter().filter(|place| is_there(place));
            places.map(|place| shown_path(&project, place)).collect()
        };
        assert_eq!(places("sh scripts/a.sh"), ["scripts/a.sh"]);
        assert_eq!(places("$(pwd)/scripts/a.sh"), ["scripts/a.sh"]);
        assert_eq!(places("cd scripts && ./a.sh"), ["scripts/./a.sh"]);
        assert_eq!(places("cat scripts/*.sh"), ["scripts"]);
        // A plain word is a file or a folder to work in, not all that is in a folder.
        assert_eq!(places("make test"), Vec::<String>::new());
    }

    #[test]
    fn the_listed_config_is_read_with_its_files_and_hooks() {
        let listed = b"file:.git/config\0core.bare\nfalse\0\
            file:.git/config\0include.path\n../shared\0\
            command line:\0core.hookspath\n/dev/null\0\
            file:/etc/x\0hook.a.b.command\nrun\nmore\0\
            file:/etc/x\0hook.a.b.enabled\0file:/etc/x\0hook.jobs\n2\0";
        let config = Config::parse(Path::new("/p"), listed);
        let files: Vec<&str> = config.files.iter().map(|f| f.to_str().unwrap()).collect();
        assert_eq!(files, ["/p/.git/config", "/p/.git/../shared", "/etc/x"]);
        let settings = vec![
            (b"command".to_vec(), Some(b"run\nmore".to_vec())),
            (b"enabled".to_vec(), None),
        ];
        assert_eq!(config.hooks, BTreeMap::from([(b"a.b".to_vec(), settings)]));
    }
}
