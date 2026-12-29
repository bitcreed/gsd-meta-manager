//! What counts as plain data in a git directory.
//!
//! Plain data is what git, git-lfs, git's own tools, GSD and Claude Code write there in
//! the course of ordinary work and later only read, show or check: objects, refs, logs,
//! the index, notes, locks and temporary files. [`PLAIN`] lists every such entry with its
//! place, the kinds of git directory it belongs to, its type and what its content has to
//! be. Whatever is not on that list is not plain data, a link and an entry that cannot be
//! read included.
//!
//! [`is_plain`] judges one entry by its type, its place and its content alone. It takes no
//! snapshot, baseline or project, so every caller in this crate gets the same answer.
//! Entries that are only sound in relation to the project (a `config`, a `commondir`, the
//! alternates, a hook) are never plain data; [`super::findings`] judges them.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileType};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{is_absence, ConfigKey};

/// The two layouts of a git directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Kind {
    /// One with objects and refs of its own: the project's, a nested repository's or a
    /// submodule's.
    Repository,
    /// The directory of a linked worktree, `<repository>/worktrees/<name>`.
    Worktree,
}

/// What the content of a file has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Content {
    /// It is only shown or stored, or git checks it itself.
    Any,
    /// The same, in a file without an execute bit.
    NotExecutable,
    Empty,
    /// One line: `ref: refs/<name>` or an id.
    Ref,
    /// The line git puts into `refs/heads` of a repository with a reftable.
    ReftableNote,
    /// Nothing, or ids, one per line.
    Ids,
    /// Nothing, or one id.
    IdOrEmpty,
    /// One id.
    Id,
    /// One id, whole or abbreviated.
    ShortId,
    /// The line `1`.
    One,
    /// Nothing, or an id and a tab at the start.
    IdAndTab,
    /// Nothing, or two ids at the start.
    TwoIds,
    /// `DIRC` at the start.
    Index,
    /// Nothing, or `DIRC` at the start.
    IndexOrEmpty,
    /// Nothing, or `# pack-refs` or an id at the start.
    PackedRefs,
    /// The names of tables, one per line.
    Tables,
    /// A line of `1` and a number at the start.
    GitkCache,
    /// One line with an absolute path.
    AbsolutePath,
    /// Relative paths, one per line.
    RelativePaths,
    /// Dots and line breaks.
    Dots,
}

/// What an entry has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Folder,
    File(Content),
}

/// One row of the list. The parts of `place` between `<` and `>` stand for the names
/// [`placeholder`] describes; `**` at the end stands for everything below.
struct Row {
    place: &'static str,
    kinds: &'static [Kind],
    what: What,
}

const R: &[Kind] = &[Kind::Repository];
const W: &[Kind] = &[Kind::Worktree];
const BOTH: &[Kind] = &[Kind::Repository, Kind::Worktree];

const fn file(place: &'static str, kinds: &'static [Kind], content: Content) -> Row {
    Row {
        place,
        kinds,
        what: What::File(content),
    }
}

const fn folder(place: &'static str, kinds: &'static [Kind]) -> Row {
    Row {
        place,
        kinds,
        what: What::Folder,
    }
}

/// The list. The lock of a file on it (`<file>.lock`) is plain data as well, see
/// [`is_plain_entry`].
const PLAIN: &[Row] = &[
    file("HEAD", BOTH, Content::Ref),
    file("ORIG_HEAD", BOTH, Content::Ids),
    file("MERGE_HEAD", BOTH, Content::Ids),
    file("CHERRY_PICK_HEAD", BOTH, Content::Ids),
    file("REVERT_HEAD", BOTH, Content::Ids),
    file("REBASE_HEAD", BOTH, Content::Ids),
    file("AUTO_MERGE", BOTH, Content::Ids),
    file("MERGE_AUTOSTASH", BOTH, Content::Ids),
    file("CLAUDE_BASE", BOTH, Content::Ids),
    file("FETCH_HEAD", BOTH, Content::IdAndTab),
    file("COMMIT_EDITMSG", BOTH, Content::Any),
    file("MERGE_MSG", BOTH, Content::Any),
    file("MERGE_MODE", BOTH, Content::Any),
    file("SQUASH_MSG", BOTH, Content::Any),
    file("TAG_EDITMSG", BOTH, Content::Any),
    file("NOTES_EDITMSG", BOTH, Content::Any),
    file("MERGE_RR", BOTH, Content::Any),
    file("ADD_EDIT.patch", BOTH, Content::Any),
    file("addp-hunk-edit.diff", BOTH, Content::Any),
    file("description", BOTH, Content::Any),
    file("gc.pid", BOTH, Content::Any),
    file("gc.log", BOTH, Content::Any),
    file("locked", W, Content::Any),
    file("GITGUI_MSG", R, Content::Any),
    file("GITGUI_BCK", R, Content::Any),
    file("gitk.cache", R, Content::GitkCache),
    file("index", BOTH, Content::Index),
    file("sharedindex.<id>", BOTH, Content::Index),
    file("sharedindex_<6>", BOTH, Content::IndexOrEmpty),
    file("index.stash.<n>", BOTH, Content::IndexOrEmpty),
    file("next-index-<n>.lock", BOTH, Content::Any),
    file("packed-refs", R, Content::PackedRefs),
    file("shallow", R, Content::Ids),
    file("shallow_<6>", R, Content::Any),
    folder("info", BOTH),
    file("info/sparse-checkout", BOTH, Content::Any),
    file("info/exclude", R, Content::Any),
    file("info/refs", R, Content::IdAndTab),
    file("info/refs_<6>", R, Content::Any),
    folder("refs", BOTH),
    folder("refs/**", BOTH),
    file("refs/**", BOTH, Content::Ref),
    file("refs/heads", BOTH, Content::ReftableNote),
    folder("logs", BOTH),
    file("logs/HEAD", BOTH, Content::TwoIds),
    folder("logs/refs", BOTH),
    folder("logs/refs/**", BOTH),
    file("logs/refs/**", BOTH, Content::TwoIds),
    folder("reftable", BOTH),
    file("reftable/tables.list", BOTH, Content::Tables),
    file("reftable/<table>", BOTH, Content::Any),
    folder("objects", R),
    folder("objects/<2hex>", R),
    file("objects/<2hex>/<id-2>", R, Content::Any),
    file("objects/<2hex>/tmp_obj_<6>", R, Content::Any),
    file("objects/maintenance.lock", R, Content::Any),
    folder("objects/pack", R),
    file("objects/pack/pack-<id>.<pack>", R, Content::Any),
    file("objects/pack/loose-<id>.<pack>", R, Content::Any),
    file("objects/pack/.tmp-<n>-pack-<id>.<pack>", R, Content::Any),
    file("objects/pack/tmp_<tmp>_<6>", R, Content::Any),
    file("objects/pack/multi-pack-index", R, Content::Any),
    file("objects/pack/multi-pack-index-<id>.bitmap", R, Content::Any),
    file("objects/pack/multi-pack-index-<id>.rev", R, Content::Any),
    folder("objects/pack/multi-pack-index.d", R),
    file(
        "objects/pack/multi-pack-index.d/multi-pack-index-chain",
        R,
        Content::Any,
    ),
    file(
        "objects/pack/multi-pack-index.d/multi-pack-index-<id>.<midx>",
        R,
        Content::Any,
    ),
    file(
        "objects/pack/multi-pack-index.d/tmp_midx_<6>",
        R,
        Content::Any,
    ),
    folder("objects/info", R),
    file("objects/info/packs", R, Content::Any),
    file("objects/info/packs_<6>", R, Content::Any),
    file("objects/info/commit-graph", R, Content::Any),
    folder("objects/info/commit-graphs", R),
    file(
        "objects/info/commit-graphs/commit-graph-chain",
        R,
        Content::Any,
    ),
    file(
        "objects/info/commit-graphs/graph-<id>.graph",
        R,
        Content::Any,
    ),
    file("objects/info/commit-graphs/tmp_graph_<6>", R, Content::Any),
    folder("rr-cache", R),
    folder("rr-cache/<id>", R),
    file("rr-cache/<id>/<rr>", R, Content::Any),
    file("rr-cache/<id>/<rr>.<n>", R, Content::Any),
    folder("lost-found", R),
    folder("lost-found/commit", R),
    file("lost-found/commit/<id>", R, Content::Any),
    folder("lost-found/other", R),
    file("lost-found/other/<id>", R, Content::Any),
    folder("lfs", R),
    folder("lfs/objects", R),
    folder("lfs/objects/<2hex>", R),
    folder("lfs/objects/<2hex>/<2hex>", R),
    file("lfs/objects/<2hex>/<2hex>/<64hex>", R, Content::Any),
    folder("lfs/tmp", R),
    folder("lfs/tmp/**", R),
    file("lfs/tmp/**", R, Content::NotExecutable),
    folder("lfs/incomplete", R),
    folder("lfs/incomplete/**", R),
    file("lfs/incomplete/**", R, Content::NotExecutable),
    folder("lfs/cache", R),
    folder("lfs/cache/**", R),
    file("lfs/cache/**", R, Content::NotExecutable),
    folder("lfs/logs", R),
    file("lfs/logs/<name>.log", R, Content::Any),
    file("lfs/lockcache.db", R, Content::Any),
    folder("branches", R),
    // git subtree keeps what it looked up under the number of its process.
    folder("subtree-cache", BOTH),
    folder("subtree-cache/<n>", BOTH),
    file("subtree-cache/<n>/<id>", BOTH, Content::Id),
    file("subtree-cache/<n>/latest_old", BOTH, Content::Id),
    file("subtree-cache/<n>/latest_new", BOTH, Content::Id),
    folder("subtree-cache/<n>/notree", BOTH),
    file("subtree-cache/<n>/notree/<id>", BOTH, Content::One),
    folder("hooks", BOTH),
    // git starts a hook by its exact name, and none ends like this.
    file("hooks/<name>.sample", BOTH, Content::Any),
    file("gsd-plan-head-before-<note>", BOTH, Content::ShortId),
    file("gsd-spawn-toplevel", W, Content::AbsolutePath),
    folder("gsd-handoff", BOTH),
    file("gsd-handoff/wave-failures", BOTH, Content::Dots),
    file("gsd-handoff/pre-merge-head", BOTH, Content::IdOrEmpty),
    file("gsd-handoff/install-failed", BOTH, Content::Empty),
    file("gsd-handoff/regression-files", BOTH, Content::RelativePaths),
    folder("modules", BOTH),
    // The parts of a submodule's name, down to its git directory.
    folder("modules/**", BOTH),
    folder("worktrees", R),
    folder("worktrees/<name>", R),
];

/// The most bytes of a file whose whole content counts.
const MAX_WHOLE: u64 = 1024 * 1024;

/// Whether the entry at `inside` of the git directory `git_dir` is plain data.
///
/// No link is followed, neither the entry nor a folder above it in the git directory. An
/// entry of a git directory further down, whatever its name and place, belongs to that one
/// and is judged with its path and kind.
pub(crate) fn is_plain(git_dir: &Path, kind: Kind, inside: &Path) -> bool {
    let mut path = git_dir.to_path_buf();
    let mut parts = inside.components().peekable();
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
        return false;
    }
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return false;
        };
        path.push(name);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return false;
        };
        if parts.peek().is_none() {
            return is_plain_entry(kind, inside, meta.file_type(), &path);
        }
        if !meta.is_dir() || is_git_directory(&path).unwrap_or(true) {
            return false;
        }
    }
    true
}

/// [`is_plain`] for the entry at `path` whose folders were looked at before.
pub(super) fn is_plain_entry(kind: Kind, inside: &Path, is: FileType, path: &Path) -> bool {
    let names: Vec<&[u8]> = inside.iter().map(OsStrExt::as_bytes).collect();
    let fits = |row: &&Row, names: &[&[u8]]| row.kinds.contains(&kind) && fits(row.place, names);
    if is.is_dir() {
        return PLAIN
            .iter()
            .any(|row| row.what == What::Folder && fits(&row, &names));
    }
    if !is.is_file() {
        return false;
    }
    let is_file_row = |row: &&Row| matches!(row.what, What::File(_));
    let listed = PLAIN
        .iter()
        .filter(is_file_row)
        .filter(|row| fits(row, &names))
        .any(|row| matches!(row.what, What::File(content) if is_sound(content, path)));
    // git writes a lock and renames it, and never reads one. A row that asks for the execute
    // bit takes any name, so it has judged such a file already.
    let is_lock = || {
        let (last, above) = names.split_last()?;
        let mut locked = above.to_vec();
        locked.push(last.strip_suffix(b".lock")?);
        PLAIN
            .iter()
            .filter(is_file_row)
            .filter(|row| row.what != What::File(Content::NotExecutable))
            .any(|row| fits(&row, &locked))
            .then_some(())
    };
    listed || is_lock().is_some()
}

/// Whether git takes the directory `path` for a git directory. This is the only place that
/// decides it, and neither the name of the directory nor its place counts.
///
/// It has a `HEAD` that is no folder, and `objects` and `refs` that git may enter, in it or
/// in the directory a `commondir` names. git also reads what `HEAD` and `commondir` say;
/// both are one write away from saying it, so that is not asked. The names are looked up and
/// not compared with a listing, so a file system that ignores case answers as it answers
/// git. For an ordinary folder `HEAD` is the only one that is looked up.
///
/// An error when one of them cannot be looked at: nobody can say then.
pub(crate) fn is_git_directory(path: &Path) -> io::Result<bool> {
    let asked = |found: io::Result<fs::Metadata>, test: fn(&fs::Metadata) -> bool| match found {
        Ok(meta) => Ok(test(&meta)),
        Err(e) if is_absence(&e) => Ok(false),
        Err(e) => Err(e),
    };
    let is_no_folder =
        |name: &str| asked(fs::symlink_metadata(path.join(name)), |meta| !meta.is_dir());
    let may_be_entered = |name: &str| {
        asked(fs::metadata(path.join(name)), |meta| {
            meta.is_dir() || is_executable(meta)
        })
    };
    Ok(is_no_folder("HEAD")?
        && (is_no_folder("commondir")? || (may_be_entered("objects")? && may_be_entered("refs")?)))
}

fn is_executable(meta: &fs::Metadata) -> bool {
    meta.permissions().mode() & 0o111 != 0
}

/// Whether a git directory has a place for an entry with this name directly in it: one on the
/// list, or one that is judged in relation to the project. Names that differ only in case
/// count as one, as on some file systems.
pub(super) fn has_a_place(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["config", "config.worktree", "commondir", "gitdir"].contains(&&*name)
        || PLAIN.iter().any(|row| {
            let first = row.place.split('/').next().unwrap_or(row.place);
            name_fits(&first.to_ascii_lowercase(), name.as_bytes())
        })
}

// ---------------------------------------------------------------- names

/// Whether the names of a path are those of `place`, which never starts with a
/// placeholder: most places differ from a path in the first byte.
fn fits(place: &str, names: &[&[u8]]) -> bool {
    let first = names.first().and_then(|name| name.first());
    if first != place.as_bytes().first() {
        return false;
    }
    let mut names = names.iter();
    for part in place.split('/') {
        let Some(name) = names.next() else {
            return false;
        };
        if part == "**" {
            return true;
        }
        if !name_fits(part, name) {
            return false;
        }
    }
    names.next().is_none()
}

/// Whether the whole of `name` is what `pattern` describes.
fn name_fits(pattern: &str, name: &[u8]) -> bool {
    let Some((before, rest)) = pattern.split_once('<') else {
        return pattern.as_bytes() == name;
    };
    let (Some((class, after)), Some(name)) =
        (rest.split_once('>'), name.strip_prefix(before.as_bytes()))
    else {
        return false;
    };
    (1..=name.len()).any(|end| placeholder(class, &name[..end]) && name_fits(after, &name[end..]))
}

/// Whether `text` is what `<class>` in a [`Row::place`] stands for.
fn placeholder(class: &str, text: &[u8]) -> bool {
    let hex = |lengths: &[usize]| lengths.contains(&text.len()) && text.iter().all(is_hex);
    match class {
        "id" => is_id(text),
        // An id without the two digits that name its folder.
        "id-2" => hex(&[38, 62]),
        "2hex" => hex(&[2]),
        "64hex" => hex(&[64]),
        "n" => text.iter().all(u8::is_ascii_digit),
        // The end of a name mkstemp(3) made up.
        "6" => text.len() == 6 && text.iter().all(u8::is_ascii_alphanumeric),
        "name" => true,
        "note" => text
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(byte)),
        "pack" => [
            &b"pack"[..],
            b"idx",
            b"rev",
            b"bitmap",
            b"mtimes",
            b"keep",
            b"promisor",
        ]
        .contains(&text),
        "tmp" => [&b"pack"[..], b"idx", b"rev", b"bitmap", b"mtimes"].contains(&text),
        "midx" => [&b"midx"[..], b"bitmap", b"rev"].contains(&text),
        "rr" => [&b"preimage"[..], b"postimage", b"thisimage"].contains(&text),
        "table" => is_table(text),
        _ => false,
    }
}

fn is_hex(byte: &u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// Whether `text` is an object id: 40 or 64 lowercase hex digits.
fn is_id(text: &[u8]) -> bool {
    matches!(text.len(), 40 | 64) && text.iter().all(is_hex)
}

/// Whether `name` is the name of a reftable: `0x<12 hex>-0x<12 hex>-<8 hex>.ref`, or
/// `.log`.
fn is_table(name: &[u8]) -> bool {
    let Some(name) = name
        .strip_suffix(b".ref")
        .or_else(|| name.strip_suffix(b".log"))
    else {
        return false;
    };
    let hex = |text: &[u8], length| text.len() == length && text.iter().all(is_hex);
    let index = |text: &[u8]| {
        text.strip_prefix(b"0x")
            .is_some_and(|digits| hex(digits, 12))
    };
    let parts: Vec<&[u8]> = name.split(|byte| *byte == b'-').collect();
    matches!(parts[..], [from, to, suffix] if index(from) && index(to) && hex(suffix, 8))
}

// ---------------------------------------------------------------- content

/// Whether the regular file at `path` holds what `content` says. One that cannot be read
/// does not.
fn is_sound(content: Content, path: &Path) -> bool {
    match content {
        Content::Any => true,
        Content::NotExecutable => {
            fs::symlink_metadata(path).is_ok_and(|meta| !is_executable(&meta))
        }
        Content::Empty => fs::symlink_metadata(path).is_ok_and(|meta| meta.len() == 0),
        Content::IdAndTab => starts(path, |text| {
            text.is_empty() || id_at_start(text).is_some_and(|rest| rest.starts_with(b"\t"))
        }),
        Content::TwoIds => starts(path, |text| {
            let second = |text: &[u8]| id_at_start(text.strip_prefix(b" ")?).map(<[u8]>::to_vec);
            text.is_empty()
                || id_at_start(text)
                    .and_then(second)
                    .is_some_and(|rest| rest.starts_with(b" "))
        }),
        Content::Index => starts(path, |text| text.starts_with(b"DIRC")),
        Content::IndexOrEmpty => starts(path, |text| text.is_empty() || text.starts_with(b"DIRC")),
        Content::PackedRefs => starts(path, |text| {
            text.is_empty() || text.starts_with(b"# pack-refs") || id_at_start(text).is_some()
        }),
        Content::GitkCache => starts(path, |text| {
            let Some(number) = text.strip_prefix(b"1 ") else {
                return false;
            };
            let digits = number.iter().take_while(|byte| byte.is_ascii_digit());
            let digits = digits.count();
            digits > 0 && number.get(digits) == Some(&b'\n')
        }),
        Content::Ref => whole(path, |text| {
            one_line(text).is_some_and(|line| is_id(line) || is_symbolic_ref(line))
        }),
        Content::ReftableNote => whole(path, |text| {
            text == b"this repository uses the reftable format\n"
        }),
        Content::Ids => whole(path, |text| lines(text).iter().all(|line| is_id(line))),
        Content::IdOrEmpty => whole(path, |text| {
            text.is_empty() || one_line(text).is_some_and(is_id)
        }),
        Content::Id => whole(path, |text| one_line(text).is_some_and(is_id)),
        Content::One => whole(path, |text| one_line(text) == Some(b"1")),
        Content::ShortId => whole(path, |text| {
            one_line(text)
                .is_some_and(|line| (4..=64).contains(&line.len()) && line.iter().all(is_hex))
        }),
        Content::Tables => whole(path, |text| lines(text).iter().all(|line| is_table(line))),
        Content::AbsolutePath => whole(path, |text| {
            one_line(text).is_some_and(|line| line.starts_with(b"/") && has_no_control(line))
        }),
        Content::RelativePaths => whole(path, |text| {
            lines(text).iter().all(|line| {
                line.first()
                    .is_some_and(|first| !matches!(first, b'/' | b'-'))
                    && has_no_control(line)
            })
        }),
        Content::Dots => whole(path, |text| {
            text.iter().all(|byte| matches!(byte, b'.' | b'\n' | b'\r'))
        }),
    }
}

/// Whether the first bytes of the file pass `test`: enough of them for two ids.
fn starts(path: &Path, test: impl Fn(&[u8]) -> bool) -> bool {
    let mut text = Vec::new();
    File::open(path)
        .and_then(|file| file.take(256).read_to_end(&mut text))
        .is_ok_and(|_| test(&text))
}

/// Whether the content of the file passes `test`. One over [`MAX_WHOLE`], or one that
/// gives fewer bytes than its size says, does not.
fn whole(path: &Path, test: impl Fn(&[u8]) -> bool) -> bool {
    read_whole(path).is_some_and(|text| test(&text))
}

/// The content of the regular file at `path`, or `None` when it is no such file, larger
/// than [`MAX_WHOLE`], unreadable or not read in full.
pub(super) fn read_whole(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_WHOLE {
        return None;
    }
    let mut text = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_WHOLE + 1).read_to_end(&mut text))
        .ok()?;
    (text.len() as u64 == meta.len()).then_some(text)
}

/// The lines of `text`; the line break at the end of the last one may be missing.
pub(super) fn lines(text: &[u8]) -> Vec<&[u8]> {
    if text.is_empty() {
        return Vec::new();
    }
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    text.split(|byte| *byte == b'\n').collect()
}

/// The only line of `text`.
pub(super) fn one_line(text: &[u8]) -> Option<&[u8]> {
    match lines(text)[..] {
        [line] => Some(line),
        _ => None,
    }
}

/// What follows the id `text` starts with.
fn id_at_start(text: &[u8]) -> Option<&[u8]> {
    let digits = text.iter().take_while(|byte| is_hex(byte)).count();
    is_id(&text[..digits]).then(|| &text[digits..])
}

/// Whether `line` is `ref: refs/<name>` with a name git accepts as far as the characters
/// go.
fn is_symbolic_ref(line: &[u8]) -> bool {
    line.strip_prefix(b"ref: refs/").is_some_and(|name| {
        !name.is_empty()
            && has_no_control(name)
            && !name.contains(&b' ')
            && !name.windows(2).any(|two| two == b"..")
    })
}

fn has_no_control(line: &[u8]) -> bool {
    !line.iter().any(u8::is_ascii_control)
}

// ---------------------------------------------------------------- configuration

/// The keys git, git-lfs and the user's ordinary commands leave in the config of a new
/// submodule or a new worktree, none of which runs a program: the section, whether the key
/// has a subsection, and the names in lowercase. `core.worktree` is judged by the caller, and
/// so is where the address of a remote leads, see [`address`].
const PLAIN_KEYS: &[(&str, bool, &[&str])] = &[
    (
        "core",
        false,
        &[
            "repositoryformatversion",
            "filemode",
            "bare",
            "logallrefupdates",
            "ignorecase",
            "precomposeunicode",
            "symlinks",
            "sparsecheckout",
            "sparsecheckoutcone",
        ],
    ),
    (
        "extensions",
        false,
        &[
            "objectformat",
            "compatobjectformat",
            "refstorage",
            "partialclone",
            "relativeworktrees",
        ],
    ),
    (
        "remote",
        true,
        &[
            "url",
            "pushurl",
            "fetch",
            "push",
            "tagopt",
            "prune",
            "promisor",
            "partialclonefilter",
        ],
    ),
    (
        "branch",
        true,
        &["remote", "pushremote", "merge", "rebase", "description"],
    ),
    (
        "submodule",
        false,
        &[
            "active",
            "recurse",
            "alternatelocation",
            "alternateerrorstrategy",
            "fetchjobs",
        ],
    ),
    (
        "submodule",
        true,
        &[
            "active",
            "url",
            "branch",
            "ignore",
            "fetchrecursesubmodules",
            "shallow",
            "update",
        ],
    ),
    ("index", false, &["sparse"]),
    ("user", false, &["name", "email"]),
    ("commit", false, &["gpgsign"]),
    ("lfs", false, &["repositoryformatversion"]),
    ("lfs", true, &["access", "locksverify"]),
];

/// Whether `key` is one of [`PLAIN_KEYS`] with a value that is no more than one.
pub(super) fn is_plain_key(key: &ConfigKey) -> bool {
    let listed = PLAIN_KEYS.iter().any(|(section, has_sub, names)| {
        *section == key.section && *has_sub == key.sub.is_some() && names.contains(&&*key.name)
    });
    listed
        && match (key.section.as_str(), key.name.as_str()) {
            ("remote", "url" | "pushurl")
            | ("submodule", "url")
            | ("branch", "remote" | "pushremote") => is_ordinary_address(&key.value),
            ("submodule", "update") => is_plain_update(&key.value),
            _ => true,
        }
}

/// Whether `value` of `submodule.<name>.update` is one of the ways git knows. Any other one
/// may name a command.
pub(super) fn is_plain_update(value: &str) -> bool {
    ["checkout", "merge", "rebase", "none"].contains(&value)
}

/// Whether `value` is the name or the address of a remote and nothing else: no
/// `<helper>::` in front, which makes git start that helper, no option, and no quote
/// inside, which git would take out.
fn is_ordinary_address(value: &str) -> bool {
    let is_scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    !value.starts_with('-')
        && !value.contains('"')
        && !value
            .split_once("::")
            .is_some_and(|(helper, _)| helper.chars().all(is_scheme))
}

/// Where the address of a remote leads, by its text alone.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Address {
    Server,
    /// To this path on this machine. A relative one starts at the folder git runs in.
    Path(PathBuf),
    /// To a path on this machine that depends on more than the text.
    Unclear,
}

/// Read `text` as git reads an address: `<scheme>://` and a colon in front of the first slash
/// name a server, except for `file://`, and everything else is a path.
pub(super) fn address(text: &str) -> Address {
    let is_scheme = |text: &str| {
        text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    };
    if let Some((scheme, rest)) = text.split_once("://") {
        if is_scheme(scheme) {
            if !scheme.eq_ignore_ascii_case("file") {
                return Address::Server;
            }
            // What stands where a server would is a folder for git.
            let path = [b"/".to_vec(), without_escapes(rest)].concat();
            return if path.contains(&0) {
                Address::Unclear
            } else {
                Address::Path(OsString::from_vec(path).into())
            };
        }
    }
    if text
        .find([':', '/'])
        .is_some_and(|at| text[at..].starts_with(':'))
    {
        return Address::Server;
    }
    if text.starts_with('~') || text.contains(|c: char| c.is_control()) {
        return Address::Unclear;
    }
    Address::Path(text.into())
}

/// `text` with each `%` and two hex digits replaced by the byte they stand for.
fn without_escapes(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((first, more)) = rest.split_first() {
        let digit = |at: usize| char::from(*more.get(at)?).to_digit(16);
        let byte = match (first, digit(0), digit(1)) {
            (b'%', Some(high), Some(low)) => u8::try_from(high * 16 + low).ok(),
            _ => None,
        };
        out.push(byte.unwrap_or(*first));
        rest = if byte.is_some() { &more[2..] } else { more };
    }
    out
}

/// Whether `name` is one of a hook git never starts.
pub(super) fn is_sample(name: &OsStr) -> bool {
    name.as_bytes().ends_with(b".sample")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const ID: &str = "0123456789abcdef0123456789abcdef01234567";
    const LONG: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// One entry of a git directory: its place, the kinds it belongs to, contents that are
    /// sound (none for a folder) and contents that are not.
    pub(in crate::launcher::push::planted) struct Example {
        pub place: String,
        pub repository: bool,
        pub worktree: bool,
        pub sound: Vec<String>,
        pub unsound: Vec<String>,
    }

    /// `kinds` holds an `R` for a repository and a `W` for a worktree.
    fn example(place: &str, kinds: &str, sound: &[&str], unsound: &[&str]) -> Example {
        let owned = |texts: &[&str]| texts.iter().map(|text| (*text).to_owned()).collect();
        Example {
            place: place.to_owned(),
            repository: kinds.contains('R'),
            worktree: kinds.contains('W'),
            sound: owned(sound),
            unsound: owned(unsound),
        }
    }

    /// The list of plain data, written out once more by example.
    pub(in crate::launcher::push::planted) fn examples() -> Vec<Example> {
        let id = &format!("{ID}\n");
        let two_ids = &format!("{ID}\n{LONG}\n");
        let twice = &format!("{ID}\n{ID}\n");
        let more = &format!("{ID} x\n");
        let gap = &format!("{ID}\n\n");
        let packed = &format!("{ID} refs/tags/x\n");
        let fetched = &format!("{ID}\t\tbranch 'main' of x\n");
        let logged = &format!("{ID} {ID} A <a> 1 +0000\tcommit\n");
        let table = "0x000000000001-0x000000000002-0a1b2c3d";
        let tables = &format!("{table}.ref\n{table}.log\n");
        let head = [
            "ref: refs/heads/main\n",
            "ref: refs/heads/.invalid\n",
            "ref: refs/heads/no-break",
            id,
        ];
        let no_head = [
            "",
            "x",
            "ref: elsewhere\n",
            "ref: refs/\n",
            "ref: refs/a b\n",
            "ref: refs/../x\n",
            twice,
        ];
        let ids = ["", id, two_ids];
        let no_ids = ["x\n", "\n", more, gap];

        let mut all = vec![
            example("HEAD", "RW", &head, &no_head),
            example("FETCH_HEAD", "RW", &["", fetched], &["x", id]),
            example("info/refs", "R", &["", fetched], &["x", id]),
            example(
                "gitk.cache",
                "R",
                &["1 12\nx y\n"],
                &["", "1\n", "2 1\n", "1 x\n"],
            ),
            example("index", "RW", &["DIRC\0"], &["", "x"]),
            example("index.stash.123", "RW", &["", "DIRC\0"], &["x"]),
            example(
                "packed-refs",
                "R",
                &["", "# pack-refs with: x\n", packed],
                &["x"],
            ),
            example("shallow", "R", &ids, &no_ids),
            example("refs/heads/a/b", "RW", &head, &no_head),
            example(
                "refs/heads",
                "RW",
                &["this repository uses the reftable format\n"],
                &["", "this repository", "x\n"],
            ),
            example("logs/HEAD", "RW", &["", logged], &["x", id, more]),
            example("logs/refs/heads/a", "RW", &["", logged], &["x", id, more]),
            example(
                "reftable/tables.list",
                "RW",
                &["", tables],
                &["x\n", "../x.ref\n"],
            ),
            example("locked", "W", &["", "any"], &[]),
            example(
                "gsd-plan-head-before-12-03_a.b",
                "RW",
                &["0a1b\n", id],
                &["", "x\n", "0a1\n", twice],
            ),
            example(
                "gsd-spawn-toplevel",
                "W",
                &["/a/b c\n"],
                &["", "a/b\n", "/a\n/b\n", "/a\tb\n"],
            ),
            example(
                "gsd-handoff/wave-failures",
                "RW",
                &["", "..\n.\n"],
                &["x\n"],
            ),
            example("gsd-handoff/pre-merge-head", "RW", &["", id], &["x", twice]),
            example("gsd-handoff/install-failed", "RW", &[""], &["x"]),
            example(
                "gsd-handoff/regression-files",
                "RW",
                &["", "tests/a b.rs\nsrc/b.rs\n"],
                &["/a\n", "-x\n", "a\tb\n", "a\n\nb\n"],
            ),
        ];
        let mut add = |place: &str, kinds: &str, sound: &[&str], unsound: &[&str]| {
            all.push(example(place, kinds, sound, unsound));
        };
        for name in [
            "AUTO_MERGE",
            "CHERRY_PICK_HEAD",
            "CLAUDE_BASE",
            "MERGE_AUTOSTASH",
            "MERGE_HEAD",
            "ORIG_HEAD",
            "REBASE_HEAD",
            "REVERT_HEAD",
        ] {
            add(name, "RW", &ids, &no_ids);
        }
        for name in [ID, LONG, "latest_old", "latest_new"] {
            let place = format!("subtree-cache/12/{name}");
            add(&place, "RW", &[id, LONG], &["", "x\n", "0a1b\n", twice]);
        }
        add(
            &format!("subtree-cache/12/notree/{ID}"),
            "RW",
            &["1\n"],
            &["", "11\n", "1\n1\n", id],
        );
        add(&format!("sharedindex.{ID}"), "RW", &["DIRC\0"], &["", "x"]);
        add("sharedindex_aB3dE6", "RW", &["", "DIRC\0"], &["x"]);
        for name in [
            "ADD_EDIT.patch",
            "COMMIT_EDITMSG",
            "MERGE_MODE",
            "MERGE_MSG",
            "MERGE_RR",
            "NOTES_EDITMSG",
            "SQUASH_MSG",
            "TAG_EDITMSG",
            "addp-hunk-edit.diff",
            "description",
            "gc.log",
            "gc.pid",
            "hooks/pre-commit.sample",
            "info/sparse-checkout",
            "next-index-123.lock",
            &format!("reftable/{table}.log"),
            &format!("reftable/{table}.ref"),
        ] {
            add(name, "RW", &["", "any"], &[]);
        }
        for name in [
            "GITGUI_BCK",
            "GITGUI_MSG",
            "info/exclude",
            "info/refs_aB3dE6",
            "lfs/cache/a/b",
            "lfs/incomplete/a/b",
            "lfs/lockcache.db",
            "lfs/logs/20260102T030405.6.log",
            "lfs/tmp/a/b",
            "objects/0a/tmp_obj_aB3dE6",
            "objects/info/commit-graph",
            "objects/info/commit-graphs/commit-graph-chain",
            "objects/info/commit-graphs/tmp_graph_aB3dE6",
            "objects/info/packs",
            "objects/info/packs_aB3dE6",
            "objects/maintenance.lock",
            "objects/pack/multi-pack-index",
            "objects/pack/multi-pack-index.d/multi-pack-index-chain",
            "objects/pack/multi-pack-index.d/tmp_midx_aB3dE6",
            "shallow_aB3dE6",
            &format!("lfs/objects/01/23/{LONG}"),
            &format!("lost-found/commit/{ID}"),
            &format!("lost-found/other/{ID}"),
            &format!("objects/0a/{}", &ID[2..]),
            &format!("objects/0a/{}", &LONG[2..]),
            &format!("objects/info/commit-graphs/graph-{ID}.graph"),
            &format!("objects/pack/multi-pack-index-{ID}.bitmap"),
            &format!("objects/pack/multi-pack-index-{ID}.rev"),
            &format!("rr-cache/{ID}/postimage"),
            &format!("rr-cache/{ID}/preimage"),
            &format!("rr-cache/{ID}/preimage.1"),
            &format!("rr-cache/{ID}/thisimage"),
        ] {
            add(name, "R", &["", "any"], &[]);
        }
        for ending in ["pack", "idx", "rev", "bitmap", "mtimes", "keep", "promisor"] {
            for start in ["pack", "loose", ".tmp-12-pack"] {
                let name = format!("objects/pack/{start}-{ID}.{ending}");
                add(&name, "R", &["any"], &[]);
            }
        }
        for name in ["pack", "idx", "rev", "bitmap", "mtimes"] {
            add(
                &format!("objects/pack/tmp_{name}_aB3dE6"),
                "R",
                &["any"],
                &[],
            );
        }
        for ending in ["midx", "bitmap", "rev"] {
            let name = format!("objects/pack/multi-pack-index.d/multi-pack-index-{ID}.{ending}");
            add(&name, "R", &["any"], &[]);
        }
        for folder in [
            "gsd-handoff",
            "hooks",
            "info",
            "logs",
            "logs/refs",
            "logs/refs/heads",
            "modules",
            "modules/a",
            "modules/a/b",
            "refs",
            "refs/heads",
            "refs/remotes/origin/a",
            "reftable",
            "subtree-cache",
            "subtree-cache/12",
            "subtree-cache/12/notree",
        ] {
            add(folder, "RW", &[], &[]);
        }
        for folder in [
            "branches",
            "lfs",
            "lfs/cache",
            "lfs/cache/a",
            "lfs/incomplete",
            "lfs/incomplete/a",
            "lfs/logs",
            "lfs/objects",
            "lfs/objects/01",
            "lfs/objects/01/23",
            "lfs/tmp",
            "lfs/tmp/a",
            "lost-found",
            "lost-found/commit",
            "lost-found/other",
            "objects",
            "objects/0a",
            "objects/info",
            "objects/info/commit-graphs",
            "objects/pack",
            "objects/pack/multi-pack-index.d",
            "rr-cache",
            &format!("rr-cache/{ID}"),
            "worktrees",
            "worktrees/a",
        ] {
            add(folder, "R", &[], &[]);
        }
        all
    }

    fn put(git_dir: &Path, place: &str, content: Option<&str>) {
        let path = git_dir.join(place);
        fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        match content {
            Some(text) => fs::write(&path, text).expect("write"),
            None => fs::create_dir_all(&path).expect("folder"),
        }
    }

    #[test]
    fn the_judge_takes_exactly_what_the_table_lists() {
        for example in examples() {
            let place = Path::new(&example.place);
            for (kind, belongs) in [
                (Kind::Repository, example.repository),
                (Kind::Worktree, example.worktree),
            ] {
                let judged = |content: Option<&str>| {
                    let dir = tempfile::tempdir().expect("dir");
                    put(dir.path(), &example.place, content);
                    is_plain(dir.path(), kind, place)
                };
                if example.sound.is_empty() {
                    assert_eq!(judged(None), belongs, "{kind:?} {place:?}");
                }
                for text in &example.sound {
                    assert_eq!(judged(Some(text)), belongs, "{kind:?} {place:?} {text:?}");
                }
                for text in &example.unsound {
                    assert!(!judged(Some(text)), "{kind:?} {place:?} {text:?}");
                }
                // The lock of a file, whatever is in it.
                if !example.sound.is_empty() {
                    let dir = tempfile::tempdir().expect("dir");
                    let lock = format!("{}.lock", example.place);
                    put(dir.path(), &lock, Some("half a li"));
                    let judged = is_plain(dir.path(), kind, Path::new(&lock));
                    assert_eq!(judged, belongs, "{kind:?} {lock}");
                }
            }
        }
    }

    #[test]
    fn every_row_of_the_list_has_an_example() {
        let examples = examples();
        for row in PLAIN {
            let has_one = examples.iter().any(|example| {
                let names: Vec<&[u8]> = example.place.split('/').map(str::as_bytes).collect();
                let kinds: Vec<Kind> = [
                    (Kind::Repository, example.repository),
                    (Kind::Worktree, example.worktree),
                ]
                .into_iter()
                .filter_map(|(kind, is)| is.then_some(kind))
                .collect();
                fits(row.place, &names)
                    && row.kinds == kinds
                    && (row.what == What::Folder) == example.sound.is_empty()
            });
            assert!(has_one, "{}", row.place);
        }
    }

    #[test]
    fn a_name_counts_in_full() {
        let dir = tempfile::tempdir().expect("dir");
        for place in [
            "head",
            "HEAD2",
            "xHEAD",
            "objects/0A/x",
            "objects/0a/0123",
            "objects/pack/pack-0123.pack",
            "objects/pack/tmp_pack_aB3dE",
            "objects/pack/tmp_pack_aB3dE67",
            "objects/info/alternates",
            "objects/info/http-alternates",
            "index.stash.",
            "index.stash.1x",
            "sharedindex.x",
            "hooks/pre-commit",
            "hooks/.sample",
            "hooks/pre-commit.sample.old",
            "gsd-plan-head-before-",
            "gsd-plan-head-before-a b",
            "branches/x",
            "info/attributes",
            "info/grafts",
            "rr-cache/x/preimage",
            "lfs/x",
            "subtree-cache/x",
            "subtree-cache/1x/latest_old",
            "subtree-cache/12/latest",
            "subtree-cache/12/0a1b",
            "subtree-cache/12/notree/x",
            "modules/x",
            "worktrees/x",
            "config",
            "config.worktree",
            "config.lock",
            "commondir",
            "gitdir",
        ] {
            put(dir.path(), place, Some("any\n"));
            for kind in [Kind::Repository, Kind::Worktree] {
                assert!(!is_plain(dir.path(), kind, Path::new(place)), "{place}");
            }
        }
        put(dir.path(), "refs/heads/x", Some(&format!("{ID}\n")));
        for place in ["../refs", "refs/../refs", "/refs", "gone", "refs/gone"] {
            assert!(
                !is_plain(dir.path(), Kind::Repository, Path::new(place)),
                "{place}"
            );
        }
        // The git directory itself.
        assert!(is_plain(dir.path(), Kind::Repository, Path::new("")));
    }

    #[test]
    fn nothing_is_judged_through_a_link_or_past_a_git_directory() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path();
        put(p, "git/objects/pack", None);
        put(p, "git/refs", None);
        put(p, "git/HEAD", Some("ref: refs/heads/main\n"));
        put(p, "git/logs/HEAD", Some(""));
        let plain = |git_dir: &str, inside: &str| {
            is_plain(&p.join(git_dir), Kind::Repository, Path::new(inside))
        };
        assert!(plain("git", "logs/HEAD"));
        std::os::unix::fs::symlink("git", p.join("link")).expect("link");
        assert!(!plain("link", "logs/HEAD"));
        std::os::unix::fs::symlink("logs", p.join("git/refs/x")).expect("link");
        assert!(!plain("git", "refs/x"));
        std::os::unix::fs::symlink("pack", p.join("git/objects/0a")).expect("link");
        put(p, "git/objects/pack/tmp_obj_aB3dE6", Some("x"));
        assert!(!plain("git", "objects/0a/tmp_obj_aB3dE6"));

        // What lies in a submodule's git directory is not judged as a part of its name.
        put(p, "git/modules/lib/x", None);
        assert!(plain("git", "modules/lib/x"));
        put(p, "git/modules/lib/HEAD", Some(""));
        put(p, "git/modules/lib/objects", None);
        put(p, "git/modules/lib/refs", None);
        assert!(plain("git", "modules/lib"));
        assert!(!plain("git", "modules/lib/x"));
    }

    #[test]
    fn a_file_that_is_too_large_or_unreadable_is_not_sound() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let judged = || is_plain(dir.path(), Kind::Repository, Path::new("shallow"));
        let line = format!("{ID}\n");
        let most = MAX_WHOLE as usize / line.len();
        put(dir.path(), "shallow", Some(&line.repeat(most)));
        assert!(judged());
        put(dir.path(), "shallow", Some(&line.repeat(most + 1)));
        assert!(!judged());
        put(dir.path(), "shallow", Some(&line));
        let path = dir.path().join("shallow");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("mode");
        if File::open(&path).is_err() {
            assert!(!judged());
        }
    }

    #[test]
    fn an_address_leads_where_git_takes_it() {
        for text in [
            "https://example.invalid/x.git",
            "ssh://git@example.invalid/x",
            "git+ssh://example.invalid/x",
            "git@example.invalid:x/y.git",
            "example.invalid:/x",
        ] {
            assert_eq!(address(text), Address::Server, "{text}");
        }
        for (text, path) in [
            ("/a/b", "/a/b"),
            ("../a", "../a"),
            ("a", "a"),
            ("./a:b", "./a:b"),
            ("a/b://c", "a/b://c"),
            ("file:///a/b", "//a/b"),
            ("file://a/b", "/a/b"),
            ("FILE:///a", "//a"),
            ("file:///%61/%2e%2E/b%", "//a/../b%"),
            ("/%61", "/%61"),
        ] {
            assert_eq!(address(text), Address::Path(path.into()), "{text}");
        }
        for text in ["~/a", "~user/a", "file:///a%00b", "a\tb"] {
            assert_eq!(address(text), Address::Unclear, "{text}");
        }
    }

    #[test]
    fn an_address_has_no_helper_and_is_no_option() {
        for address in [
            "",
            "origin",
            "../lib.git",
            "/srv/a b.git",
            "https://example.invalid/a.git",
            "ssh://[::1]/a.git",
            "git@example.invalid:a.git",
            "file:///a::b",
        ] {
            assert!(is_ordinary_address(address), "{address}");
        }
        for other in ["ext::x", "fd::3", "a+b::x", "::x", "-x", "ex\"t::\"x"] {
            assert!(!is_ordinary_address(other), "{other}");
        }
    }

    /// The answer of git itself, for a folder in which it is started.
    fn git_takes_it_for_one(path: &Path) -> bool {
        let args = [
            "-C",
            &path.to_string_lossy(),
            "rev-parse",
            "--absolute-git-dir",
        ];
        let args = args.iter().map(Into::into).collect();
        let budget = std::time::Duration::from_secs(60);
        let run = crate::launcher::push::git_mirror_only(args, budget);
        run.success && Path::new(&run.stdout) == fs::canonicalize(path).expect("canonical")
    }

    #[test]
    fn the_layout_is_the_one_git_goes_by() {
        type Make = fn(&Path);
        const HEAD: &str = "ref: refs/heads/main\n";
        fn all(p: &Path) {
            put(p, "HEAD", Some(HEAD));
            put(p, "objects", None);
            put(p, "refs", None);
        }
        fn file_as_objects(p: &Path, mode: u32) {
            put(p, "HEAD", Some(HEAD));
            put(p, "refs", None);
            put(p, "objects", Some(""));
            fs::set_permissions(p.join("objects"), fs::Permissions::from_mode(mode)).expect("mode");
        }
        fn link(target: &str, at: &Path) {
            std::os::unix::fs::symlink(target, at).expect("link");
        }
        // The answer here, and that of git.
        let layouts: [(&str, Make, bool, bool); 14] = [
            ("nothing", |_| {}, false, false),
            ("all three", all, true, true),
            (
                "no HEAD",
                |p| {
                    put(p, "objects", None);
                    put(p, "refs", None);
                },
                false,
                false,
            ),
            (
                "no refs",
                |p| {
                    put(p, "HEAD", Some(HEAD));
                    put(p, "objects", None);
                },
                false,
                false,
            ),
            (
                "a folder as HEAD",
                |p| {
                    all(p);
                    fs::remove_file(p.join("HEAD")).expect("remove");
                    put(p, "HEAD", None);
                },
                false,
                false,
            ),
            (
                "a link as HEAD",
                |p| {
                    all(p);
                    fs::remove_file(p.join("HEAD")).expect("remove");
                    link("refs/heads/gone", &p.join("HEAD"));
                },
                true,
                true,
            ),
            (
                "a link as objects",
                |p| {
                    all(p);
                    fs::rename(p.join("objects"), p.join("elsewhere")).expect("move");
                    link("elsewhere", &p.join("objects"));
                },
                true,
                true,
            ),
            (
                "a link to nothing as objects",
                |p| {
                    all(p);
                    fs::remove_dir(p.join("objects")).expect("remove");
                    link("elsewhere", &p.join("objects"));
                },
                false,
                false,
            ),
            (
                "an executable as objects",
                |p| file_as_objects(p, 0o755),
                true,
                true,
            ),
            (
                "a file as objects",
                |p| file_as_objects(p, 0o644),
                false,
                false,
            ),
            (
                "a commondir",
                |p| {
                    put(p, "HEAD", Some(HEAD));
                    put(p, "commondir", Some("elsewhere\n"));
                    put(p, "elsewhere/objects", None);
                    put(p, "elsewhere/refs", None);
                },
                true,
                true,
            ),
            // What the files say is not asked, so here the answer is the wider one.
            (
                "a commondir that leads nowhere",
                |p| {
                    put(p, "HEAD", Some(HEAD));
                    put(p, "commondir", Some("elsewhere\n"));
                },
                true,
                false,
            ),
            (
                "an empty HEAD",
                |p| {
                    all(p);
                    put(p, "HEAD", Some(""));
                },
                true,
                false,
            ),
            (
                "a link to elsewhere as HEAD",
                |p| {
                    all(p);
                    fs::remove_file(p.join("HEAD")).expect("remove");
                    link("elsewhere", &p.join("HEAD"));
                },
                true,
                false,
            ),
        ];
        for (what, make, here, of_git) in layouts {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("x");
            fs::create_dir(&path).expect("folder");
            make(&path);
            assert_eq!(is_git_directory(&path).ok(), Some(here), "{what}");
            assert_eq!(git_takes_it_for_one(&path), of_git, "{what}: git");
        }
    }

    #[test]
    fn a_folder_that_cannot_be_asked_is_an_error() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("x");
        fs::create_dir(&path).expect("folder");
        std::os::unix::fs::symlink("HEAD", path.join("objects")).expect("link");
        std::os::unix::fs::symlink("objects", path.join("HEAD")).expect("link");
        assert!(
            is_git_directory(&path).is_err(),
            "links that lead in a circle"
        );
    }

    #[test]
    fn an_entry_of_a_repository_further_down_is_not_judged_by_the_folders_above_it() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path();
        for at in ["lfs/tmp/x", "modules/x", "refs/heads/x"] {
            put(p, &format!("{at}/HEAD"), Some("ref: refs/heads/main\n"));
            put(p, &format!("{at}/refs/heads/a"), Some(&format!("{ID}\n")));
            put(p, &format!("{at}/objects"), None);
            let judged = |inside: &str| is_plain(p, Kind::Repository, Path::new(inside));
            assert!(!judged(&format!("{at}/refs/heads/a")), "{at}");
            assert!(judged(at), "{at}: the folder itself");
        }
    }

    #[test]
    fn a_name_has_a_place_in_a_git_directory_whatever_its_case() {
        for name in [
            "HEAD",
            "head",
            "hooks",
            "Hooks",
            "config",
            "CONFIG",
            "modules",
            "commondir",
        ] {
            assert!(has_a_place(name), "{name}");
        }
        for name in [
            "",
            "src",
            "HEAD2",
            "README.md",
            ".git",
            "config.toml",
            "tests",
        ] {
            assert!(!has_a_place(name), "{name}");
        }
    }
}
