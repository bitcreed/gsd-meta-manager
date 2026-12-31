//! `DIRECTION.md` writes. The body is the human's, saved by any editor at any instant; only a
//! leading `---` block with [`FM_MARKER`] is the tool's.
//! A plain rename would revert a save made after the read, so the tool swaps with
//! `renameat2(RENAME_EXCHANGE)` (no fallback), checks the displaced body and swaps back on a
//! mismatch; the newest save wins, and one that cannot be put back is kept as
//! `DIRECTION.md.saved.<pid>.<n>`.
//! A half-saved body is never written back. Linux and macOS only.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use regex::Regex;

#[cfg(unix)]
use crate::driver::lock::{acquire_at_with_retry, RunLock};
#[cfg(unix)]
use crate::error::LockError;

/// The marker that makes a leading `---` block the tool's.
pub const FM_MARKER: &str = "generated_by: driverctl";
/// The human-owned direction file inside a run directory.
pub const DIRECTION_FILE: &str = "DIRECTION.md";
/// The advisory lock shared by every gsd-mm writer of `DIRECTION.md`.
pub const DIRECTION_LOCK_FILE: &str = "DIRECTION.lock";
pub const TEMP_PREFIX: &str = ".DIRECTION.md.fm.";
/// The name prefix of a human save that could not be put back at `DIRECTION.md`.
/// Nothing deletes such a file.
pub const SAVED_PREFIX: &str = "DIRECTION.md.saved.";
/// How long [`direction_lock`] retries before giving up.
pub const DIRECTION_LOCK_BUDGET: Duration = Duration::from_secs(2);
/// How many exchange-verify attempts one splice makes.
pub const SPLICE_TRIES: u32 = 5;

/// `Some` block only for a leading `---` line, a closing `---` line and [`FM_MARKER`] inside; an
/// unmarked human block is body. The body is byte-exact.
pub fn split_frontmatter(text: &str) -> (Option<&str>, &str) {
    let open_len = if text.starts_with("---\n") {
        4
    } else if text.starts_with("---\r\n") {
        5
    } else {
        return (None, text);
    };

    let mut pos = open_len;
    while pos < text.len() {
        let Some(rel) = text[pos..].find('\n') else {
            // The last line has no terminator: not a closing delimiter line.
            break;
        };
        let line_end = pos + rel;
        let line = text[pos..line_end]
            .strip_suffix('\r')
            .unwrap_or(&text[pos..line_end]);
        if line == "---" {
            let block_end = line_end + 1;
            if text[open_len..pos].contains(FM_MARKER) {
                return (Some(&text[..block_end]), &text[block_end..]);
            }
            return (None, text);
        }
        pos = line_end + 1;
    }
    (None, text)
}

/// An in-place editor save can be seen half done, so a body without `## Direction` and `## Items`
/// is never written back.
pub fn body_sane(body: &str) -> bool {
    body.contains("## Direction") && body.contains("## Items")
}

/// One `### I-NN` item and its `- budget:` pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectionItem {
    /// The item id, e.g. `I-01`.
    pub id: String,
    /// `k=v` integer pairs from the item's `- budget:` line; non-integers skipped.
    pub budget: BTreeMap<String, i64>,
}

/// What [`parse_direction`] read out of a body.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirectionInfo {
    /// The word after `- control:`, lower-cased, if any.
    pub control: Option<String>,
    /// Items in document order.
    pub items: Vec<DirectionItem>,
}

/// `pub(crate)` because `driver::steer` reads the same line: a second regex could disagree about
/// which line is the human's control.
pub(crate) fn control_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Deliberately looser than the lint's `- control: <word>`: the human's pause is a
    // safety control, so an indented line, extra spaces or any letter case still read.
    RE.get_or_init(|| {
        Regex::new(r"(?mi)^[ \t]*-[ \t]+control[ \t]*:[ \t]*(\w+)").expect("control regex")
    })
}

/// The words a `- control:` line may hold, in the order the steering chooser lists
/// them.
pub const CONTROL_WORDS: [&str; 3] = ["run", "pause", "stop"];

/// `Some` for `pause` or `stop` in any case and spacing. The one matcher for the store's
/// `dispatched` refusal and the launcher gate, so neither fails open on `Pause`.
pub fn control_hold(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "pause" => Some("pause"),
        "stop" => Some("stop"),
        _ => None,
    }
}

/// `pub(crate)` for the same reason as [`control_re`]: `driver::steer` is the second caller.
pub(crate) fn item_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^### (I-\d+)\b").expect("item regex"))
}

fn budget_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?m)^- budget:\s*(.+)$").expect("budget regex"))
}

/// Comments become spaces, newlines kept, so offsets and lines match `text`; an unterminated one
/// runs to the end. Shared with the `driver check` lint.
pub fn blank_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let end = tail.find("-->").map_or(tail.len(), |i| i + "-->".len());
        out.extend(tail[..end].chars().flat_map(|c| {
            // One ASCII space per byte keeps offsets identical to the input.
            let n = if c == '\n' { 0 } else { c.len_utf8() };
            let spaces = std::iter::repeat_n(' ', n);
            let newline = std::iter::once('\n').take(usize::from(c == '\n'));
            newline.chain(spaces)
        }));
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// The `## ` section a DIRECTION body line belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    /// Before the first `## ` heading.
    Preamble,
    Direction,
    Items,
    /// Under any other `## ` heading.
    Other,
}

/// `None` when `line` is not a `## ` heading. Shared by the parser and the lint.
pub fn section_heading(line: &str) -> Option<Section> {
    let line = line.trim_end();
    if !(line.starts_with("## ") || line == "##") {
        return None;
    }
    Some(match line.trim() {
        "## Direction" => Section::Direction,
        "## Items" => Section::Items,
        _ => Section::Other,
    })
}

/// Never fails: an unreadable field is absent. As the `driver check` lint, it blanks HTML comments
/// and counts `### I-n` items only under `## Items`.
pub fn parse_direction(body: &str) -> DirectionInfo {
    let blanked = blank_comments(body);
    // With several `- control:` lines a `pause` or `stop` wins over `run`: an ambiguous file holds
    // the run rather than spending on.
    let mut control: Option<String> = None;
    for caps in control_re().captures_iter(&blanked) {
        let word = caps[1].to_ascii_lowercase();
        let holds = control_hold(&word).is_some();
        if control.is_none() || (holds && control.as_deref().and_then(control_hold).is_none()) {
            control = Some(word);
        }
    }

    let mut items_text = String::new();
    let mut section = Section::Preamble;
    for line in blanked.lines() {
        if let Some(next) = section_heading(line) {
            section = next;
        } else if section == Section::Items {
            items_text.push_str(line);
            items_text.push('\n');
        }
    }
    let body = items_text.as_str();

    let starts: Vec<(usize, usize, String)> = item_re()
        .captures_iter(body)
        .filter_map(|c| {
            let whole = c.get(0)?;
            Some((whole.start(), whole.end(), c.get(1)?.as_str().to_string()))
        })
        .collect();

    let mut items = Vec::with_capacity(starts.len());
    for (i, (_, end, id)) in starts.iter().enumerate() {
        let seg_end = starts.get(i + 1).map_or(body.len(), |next| next.0);
        let segment = &body[*end..seg_end];
        let mut budget = BTreeMap::new();
        if let Some(caps) = budget_re().captures(segment) {
            for kv in caps[1].split(',') {
                if let Some((k, v)) = kv.split_once('=') {
                    if let Ok(n) = v.trim().parse::<i64>() {
                        budget.insert(k.trim().to_string(), n);
                    }
                }
            }
        }
        items.push(DirectionItem {
            id: id.clone(),
            budget,
        });
    }
    DirectionInfo { control, items }
}

pub fn direction_lock_path(run_dir: &Path) -> PathBuf {
    run_dir.join(DIRECTION_LOCK_FILE)
}

/// Every gsd-mm writer of `DIRECTION.md` takes this lock, retried for [`DIRECTION_LOCK_BUDGET`];
/// dropping the guard releases it.
#[cfg(unix)]
pub fn direction_lock(run_dir: &Path) -> Result<RunLock, LockError> {
    acquire_at_with_retry(
        &direction_lock_path(run_dir),
        "direction-edit",
        std::process::id(),
        DIRECTION_LOCK_BUDGET,
    )
}

/// How one splice or body write ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpliceOutcome {
    /// The new content is in place and the human's body bytes were preserved.
    Ok,
    /// The body lacked `## Direction` or `## Items`; the file is untouched.
    SkippedInsaneBody,
    /// Every attempt lost a race with a human save; the human's bytes stand.
    GaveUp,
    /// The run dir has no `DIRECTION.md`; nothing was created.
    NoDirection,
}

impl SpliceOutcome {
    /// The stable string for logs and the race-test output.
    pub fn as_str(self) -> &'static str {
        match self {
            SpliceOutcome::Ok => "ok",
            SpliceOutcome::SkippedInsaneBody => "skipped-insane-body",
            SpliceOutcome::GaveUp => "gave-up",
            SpliceOutcome::NoDirection => "no-direction",
        }
    }
}

/// An outcome plus whether `DIRECTION.lock` could be taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpliceReport {
    pub outcome: SpliceOutcome,
    /// `true` when the lock budget elapsed and the operation proceeded without
    /// it; the store logs `direction-lock-timeout`.
    pub lock_timed_out: bool,
}

/// A failure of the file layer, distinct from a lost race (which is an outcome).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectionError {
    /// A filesystem or lock fault.
    Io { detail: String },
    /// The frontmatter block handed to [`splice_frontmatter`] is not a tool block.
    InvalidBlock { detail: String },
    /// [`write_body`]'s edit produced a body without both section headers.
    InsaneNewBody,
    /// `renameat2(RENAME_EXCHANGE)` is not available on this target.
    UnsupportedPlatform { detail: String },
}

impl fmt::Display for DirectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DirectionError::Io { detail } => write!(f, "DIRECTION.md I/O failed: {detail}"),
            DirectionError::InvalidBlock { detail } => {
                write!(f, "not a driverctl frontmatter block: {detail}")
            }
            DirectionError::InsaneNewBody => write!(
                f,
                "refusing to write a DIRECTION.md body without both `## Direction` and `## Items`"
            ),
            DirectionError::UnsupportedPlatform { detail } => {
                write!(f, "unsupported platform: {detail}")
            }
        }
    }
}

impl std::error::Error for DirectionError {}

/// Replaces only the leading tool block. `fm` must start with `---\n`, end with `\n---\n` and
/// contain [`FM_MARKER`].
pub fn splice_frontmatter(run_dir: &Path, fm: &str) -> Result<SpliceReport, DirectionError> {
    if !(fm.starts_with("---\n") && fm.ends_with("\n---\n") && fm.contains(FM_MARKER)) {
        return Err(DirectionError::InvalidBlock {
            detail: format!(
                "a block must start with `---\\n`, end with `\\n---\\n` and contain `{FM_MARKER}`"
            ),
        });
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        imp::splice(run_dir, fm)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = run_dir;
        Err(unsupported())
    }
}

/// Every gsd-mm edit of the body goes through this, to share the lock and exchange-verify loop with
/// the splice. `edit` may run again after a racing save; an unchanged body is not written.
pub fn write_body<F: FnMut(&str) -> String>(
    run_dir: &Path,
    edit: F,
) -> Result<SpliceReport, DirectionError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        imp::write_body(run_dir, edit)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (run_dir, edit);
        Err(unsupported())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn unsupported() -> DirectionError {
    DirectionError::UnsupportedPlatform {
        detail: "an atomic rename exchange needs Linux or macOS".to_string(),
    }
}

/// Only [`TEMP_PREFIX`] entries. Pick `older_than` long enough that a concurrent [`write_body`]
/// temp in flight is never swept.
pub fn sweep_stale_temps(run_dir: &Path, older_than: Duration) -> std::io::Result<usize> {
    let cutoff = SystemTime::now().checked_sub(older_than);
    let mut removed = 0;
    for entry in std::fs::read_dir(run_dir)? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX) {
            continue;
        }
        let modified = match entry.metadata().and_then(|m| m.modified()) {
            Ok(modified) => modified,
            Err(_) => continue,
        };
        let stale = cutoff.is_some_and(|cutoff| modified < cutoff);
        if stale && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use rustix::fs::{renameat_with, RenameFlags};

    use super::{
        body_sane, direction_lock, split_frontmatter, DirectionError, SpliceOutcome, SpliceReport,
        DIRECTION_FILE, SAVED_PREFIX, SPLICE_TRIES, TEMP_PREFIX,
    };
    use crate::error::LockError;
    use crate::state_reader::driver_frontmatter::{read_run_file_capped, DIRECTION_READ_MAX_BYTES};

    /// Test-only seam: fires where a human save can race the exchange-verify loop.
    #[cfg(test)]
    pub(super) mod race_hook {
        use std::cell::RefCell;

        /// Where in the loop the hook fires.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub(crate) enum Point {
            /// The temp is written and fsynced; the exchange is next.
            BeforeExchange,
            /// The tool's file was just exchanged in; nothing verified yet.
            AfterExchange,
            /// A mismatch was just exchanged back.
            AfterExchangeBack,
            /// A give-back round is about to exchange the newer file in.
            BeforeGiveBack,
            /// An exchange (the exchange back after a mismatch, or a give-back
            /// round) found no `DIRECTION.md`; the no-replace rename is next.
            BeforeRestore,
        }

        type Hook = Box<dyn FnMut(Point)>;

        thread_local! {
            static HOOK: RefCell<Option<Hook>> = RefCell::new(None);
        }

        /// Install `hook` for the calling thread (replacing any previous one).
        pub(crate) fn set(hook: impl FnMut(Point) + 'static) {
            HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
        }

        pub(crate) fn clear() {
            HOOK.with(|h| *h.borrow_mut() = None);
        }

        pub(super) fn fire(point: Point) {
            HOOK.with(|h| {
                if let Some(hook) = h.borrow_mut().as_mut() {
                    hook(point);
                }
            });
        }
    }

    /// Process-wide counter that makes every temp name unique within a process.
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    /// Exchanges one give-back makes while newer saves keep arriving before it gives up; also
    /// bounds the retries in `exchange_or_restore`.
    const GIVE_BACK_ROUNDS: u32 = 8;

    /// Inode and bytes (`None` when unreadable or over 1 MiB). Only this process renames to or from
    /// a temp name, so equal values are the same unchanged file.
    #[derive(PartialEq, Eq)]
    struct Seen {
        dev: u64,
        ino: u64,
        bytes: Option<Vec<u8>>,
    }

    fn seen(path: &Path) -> std::io::Result<Seen> {
        let meta = std::fs::symlink_metadata(path)?;
        Ok(Seen {
            dev: meta.dev(),
            ino: meta.ino(),
            bytes: read_run_file_capped(path).ok(),
        })
    }

    /// What the caller wants written for the body it was just shown.
    enum Plan {
        /// The body is not fit to build on; leave the file alone.
        Skip,
        /// The full new file content.
        Write(String),
        /// Body unchanged: write nothing, so inode and mtime stay and the watcher sees no event.
        Keep,
    }

    fn io_err(context: impl std::fmt::Display, err: impl std::fmt::Display) -> DirectionError {
        DirectionError::Io {
            detail: format!("{context}: {err}"),
        }
    }

    pub(super) fn splice(run_dir: &Path, fm: &str) -> Result<SpliceReport, DirectionError> {
        locked(run_dir, || {
            run_loop(run_dir, |_block, body| {
                if body_sane(body) {
                    Ok(Plan::Write(format!("{fm}{body}")))
                } else {
                    Ok(Plan::Skip)
                }
            })
        })
    }

    pub(super) fn write_body<F: FnMut(&str) -> String>(
        run_dir: &Path,
        mut edit: F,
    ) -> Result<SpliceReport, DirectionError> {
        locked(run_dir, || {
            run_loop(run_dir, |block, body| {
                let new_body = edit(body);
                if new_body == body {
                    return Ok(Plan::Keep);
                }
                if !body_sane(&new_body) {
                    return Err(DirectionError::InsaneNewBody);
                }
                Ok(Plan::Write(format!(
                    "{}{new_body}",
                    block.unwrap_or_default()
                )))
            })
        })
    }

    /// Runs `body` holding `DIRECTION.lock` when it can be had.
    fn locked(
        run_dir: &Path,
        body: impl FnOnce() -> Result<SpliceOutcome, DirectionError>,
    ) -> Result<SpliceReport, DirectionError> {
        // An absent file creates nothing, not even the lock.
        if !run_dir.join(DIRECTION_FILE).exists() {
            return Ok(SpliceReport {
                outcome: SpliceOutcome::NoDirection,
                lock_timed_out: false,
            });
        }
        let (guard, lock_timed_out) = match direction_lock(run_dir) {
            Ok(guard) => (Some(guard), false),
            // A sandboxed process may be holding it: proceed without.
            Err(LockError::HeldBy { .. } | LockError::HeldByUnknownRun) => (None, true),
            Err(other) => return Err(io_err("DIRECTION.lock", other)),
        };
        let outcome = body()?;
        drop(guard);
        Ok(SpliceReport {
            outcome,
            lock_timed_out,
        })
    }

    fn exchange(dir: &File, a: &str, b: &str) -> rustix::io::Result<()> {
        renameat_with(dir, a, dir, b, RenameFlags::EXCHANGE)
    }

    /// Adds a hint for `NOTSUP` and `INVAL` (the filesystem cannot swap names). The label is
    /// portable on purpose: Linux uses `renameat2`, macOS `renameatx_np`.
    fn exchange_failure_detail(errno: rustix::io::Errno) -> String {
        if errno == rustix::io::Errno::NOTSUP || errno == rustix::io::Errno::INVAL {
            format!("{errno} (this filesystem does not support an atomic rename exchange)")
        } else {
            errno.to_string()
        }
    }

    #[cfg(test)]
    mod exchange_failure_tests {
        use super::exchange_failure_detail;

        #[test]
        fn an_unsupported_filesystem_errno_gets_the_hint() {
            for errno in [rustix::io::Errno::NOTSUP, rustix::io::Errno::INVAL] {
                let text = exchange_failure_detail(errno);
                assert!(
                    text.contains("this filesystem does not support an atomic rename exchange"),
                    "{text}"
                );
                assert!(text.contains(&errno.to_string()), "{text}");
            }
        }

        #[test]
        fn any_other_errno_is_the_bare_errno_text() {
            let errno = rustix::io::Errno::ACCESS;
            assert_eq!(exchange_failure_detail(errno), errno.to_string());
        }
    }

    /// Fsynced before the exchange, so a power loss cannot surface an empty file.
    fn write_temp(path: &Path, content: &str, mode: u32) -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        file.write_all(content.as_bytes())?;
        file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        file.sync_all()
    }

    /// Moves the file to a name no sweep removes, never replacing one, and returns the sentence for
    /// the error. If that fails too, the sentence says it will be deleted at the temp name.
    pub(super) fn set_aside(dir: &File, temp_name: &str, temp_path: &Path) -> String {
        let saved_name = temp_name.replacen(TEMP_PREFIX, SAVED_PREFIX, 1);
        match renameat_with(dir, temp_name, dir, &saved_name, RenameFlags::NOREPLACE) {
            Ok(()) => format!(
                "the displaced file is kept at {}",
                temp_path.with_file_name(&saved_name).display()
            ),
            Err(errno) => format!(
                "a displaced file was left at {} because it could not be renamed ({errno}), \
                 and the next launch of this run deletes a file there once it is a minute \
                 old, so copy it out first",
                temp_path.display()
            ),
        }
    }

    /// What [`exchange_or_restore`] did.
    enum PutBack {
        /// The file at the temp name is now at `DIRECTION.md`, and whatever was
        /// there is now at the temp name.
        Exchanged,
        /// `DIRECTION.md` was absent; the file at the temp name was renamed into
        /// place by a no-replace rename and the temp name is now free.
        Restored,
    }

    /// Exchanges the temp file with `DIRECTION.md`, or restores it by a no-replace rename when that
    /// is absent. Never a plain rename or unlink: the temp holds a human's bytes.
    fn exchange_or_restore(
        dir: &File,
        temp_name: &str,
        temp_path: &Path,
        failed: &str,
    ) -> Result<PutBack, DirectionError> {
        for _ in 0..GIVE_BACK_ROUNDS {
            match exchange(dir, temp_name, DIRECTION_FILE) {
                Ok(()) => return Ok(PutBack::Exchanged),
                Err(errno) if errno == rustix::io::Errno::NOENT => {
                    #[cfg(test)]
                    race_hook::fire(race_hook::Point::BeforeRestore);

                    match renameat_with(dir, temp_name, dir, DIRECTION_FILE, RenameFlags::NOREPLACE)
                    {
                        Ok(()) => return Ok(PutBack::Restored),
                        // A file was created in between: exchange with it.
                        Err(e) if e == rustix::io::Errno::EXIST => continue,
                        // Never unlink here: the temp holds a human's bytes.
                        Err(e) => {
                            return Err(io_err(
                                format!(
                                    "{failed}; DIRECTION.md was absent and the no-replace \
                                     restore failed; {}",
                                    set_aside(dir, temp_name, temp_path)
                                ),
                                e,
                            ));
                        }
                    }
                }
                Err(errno) => {
                    // Never unlink here: the temp name holds a human's bytes.
                    return Err(io_err(
                        format!("{failed}; {}", set_aside(dir, temp_name, temp_path)),
                        errno,
                    ));
                }
            }
        }
        Err(io_err(
            format!(
                "{failed}; DIRECTION.md kept disappearing and reappearing; {}",
                set_aside(dir, temp_name, temp_path)
            ),
            format!("{GIVE_BACK_ROUNDS} restore attempts did not settle"),
        ))
    }

    /// The error for a file that an exchange back left at the temp name and that could
    /// not be looked at: it may be a human's save, so it is set aside.
    fn unreadable_after_exchange(
        dir: &File,
        temp_name: &str,
        temp_path: &Path,
        err: std::io::Error,
    ) -> DirectionError {
        io_err(
            format!(
                "could not check the file that came back from DIRECTION.md; {}",
                set_aside(dir, temp_name, temp_path)
            ),
            err,
        )
    }

    /// Exchanges the newer file into place. If what comes back is not `expect` unchanged, it is
    /// newer still and goes in the same way. Nothing is unlinked without a newer one in place, or
    /// renamed over.
    fn give_back_newest(
        dir: &File,
        temp_name: &str,
        temp_path: &Path,
        mut expect: Option<Seen>,
        mut placing: Seen,
    ) -> Result<(), DirectionError> {
        for _ in 0..GIVE_BACK_ROUNDS {
            #[cfg(test)]
            race_hook::fire(race_hook::Point::BeforeGiveBack);

            match exchange_or_restore(dir, temp_name, temp_path, "could not put a newer save back")?
            {
                PutBack::Exchanged => {}
                // `DIRECTION.md` was absent: whoever removed it unlinked the older file, which is
                // not ours to restore.
                PutBack::Restored => return Ok(()),
            }
            let back = seen(temp_path)
                .map_err(|e| unreadable_after_exchange(dir, temp_name, temp_path, e))?;
            if expect.as_ref() == Some(&back) {
                let _ = std::fs::remove_file(temp_path);
                return Ok(());
            }
            expect = Some(std::mem::replace(&mut placing, back));
        }
        Err(io_err(
            format!(
                "newer saves kept arriving; the newest save is the displaced one; {}",
                set_aside(dir, temp_name, temp_path)
            ),
            format!("{GIVE_BACK_ROUNDS} give-back exchanges did not settle"),
        ))
    }

    /// The exchange-verify loop shared by the splice and the body write.
    fn run_loop<P>(run_dir: &Path, mut plan: P) -> Result<SpliceOutcome, DirectionError>
    where
        P: FnMut(Option<&str>, &str) -> Result<Plan, DirectionError>,
    {
        let target = run_dir.join(DIRECTION_FILE);
        let dir = File::open(run_dir).map_err(|e| io_err(run_dir.display(), e))?;

        for attempt in 0..SPLICE_TRIES {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(5 * u64::from(attempt)));
            }
            // Guarded and capped: a planted entry (a link, a FIFO, an oversized file)
            // can neither park this loop under the lock nor make it allocate without
            // bound.
            let bytes = match read_run_file_capped(&target) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(SpliceOutcome::NoDirection)
                }
                Err(e) => return Err(io_err(target.display(), e)),
            };
            // Non-UTF-8 is most likely a half-done in-place save: retry.
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            let (block, body) = split_frontmatter(&text);
            let new_content = match plan(block, body)? {
                Plan::Skip => return Ok(SpliceOutcome::SkippedInsaneBody),
                Plan::Keep => return Ok(SpliceOutcome::Ok),
                Plan::Write(content) => content,
            };
            // Refuse an over-cap file before any temp exists: exchanged back it reads as `bytes:
            // None`, misses the own-file check, and `give_back_newest` would install it as a human
            // save.
            if new_content.len() as u64 > DIRECTION_READ_MAX_BYTES {
                return Err(io_err(
                    target.display(),
                    "the new content would be larger than 1 MiB",
                ));
            }
            let mode = match std::fs::metadata(&target) {
                Ok(meta) => meta.permissions().mode() & 0o7777,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(SpliceOutcome::NoDirection)
                }
                Err(e) => return Err(io_err(target.display(), e)),
            };

            let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let temp_name = format!("{TEMP_PREFIX}{}.{n}", std::process::id());
            let temp_path = run_dir.join(&temp_name);
            if let Err(e) = write_temp(&temp_path, &new_content, mode) {
                // A file that was already there is not ours: it may be a stranded save.
                if e.kind() != std::io::ErrorKind::AlreadyExists {
                    let _ = std::fs::remove_file(&temp_path);
                }
                // Without the counted name, so the same fault always reads the same.
                return Err(io_err(
                    format!("could not write a temp file in {}", run_dir.display()),
                    e,
                ));
            }

            #[cfg(test)]
            race_hook::fire(race_hook::Point::BeforeExchange);

            // Our file goes in and the displaced inode comes back to the temp name. No fallback to
            // a plain rename.
            match exchange(&dir, &temp_name, DIRECTION_FILE) {
                Ok(()) => {}
                Err(errno) if errno == rustix::io::Errno::NOENT => {
                    let _ = std::fs::remove_file(&temp_path);
                    return Ok(SpliceOutcome::NoDirection);
                }
                Err(errno) => {
                    let _ = std::fs::remove_file(&temp_path);
                    return Err(io_err(
                        "atomic rename exchange",
                        exchange_failure_detail(errno),
                    ));
                }
            }

            #[cfg(test)]
            race_hook::fire(race_hook::Point::AfterExchange);

            // Compare body bytes, not inode identity; an unreadable or non-UTF-8 displaced file is
            // a mismatch.
            let displaced = seen(&temp_path).ok();
            let displaced_matches = displaced
                .as_ref()
                .and_then(|d| d.bytes.as_deref())
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .is_some_and(|text| split_frontmatter(text).1 == body);
            if displaced_matches {
                let _ = std::fs::remove_file(&temp_path);
                return Ok(SpliceOutcome::Ok);
            }

            // A human save raced us: give that inode back. The temp name then holds what was at
            // `DIRECTION.md` just before.
            match exchange_or_restore(&dir, &temp_name, &temp_path, "could not exchange back")? {
                PutBack::Exchanged => {
                    #[cfg(test)]
                    race_hook::fire(race_hook::Point::AfterExchangeBack);
                }
                // The human's save is back at `DIRECTION.md` and the temp name is free: retry from
                // a fresh read.
                PutBack::Restored => continue,
            }
            let back = seen(&temp_path)
                .map_err(|e| unreadable_after_exchange(&dir, &temp_name, &temp_path, e))?;
            if back.bytes.as_deref() == Some(new_content.as_bytes()) {
                // Our own stale file: drop it and try again.
                let _ = std::fs::remove_file(&temp_path);
                continue;
            }
            // A newer save sits at the temp name: put it back by exchange, never a plain rename,
            // which would revert a still newer one.
            give_back_newest(&dir, &temp_name, &temp_path, displaced, back)?;
        }
        Ok(SpliceOutcome::GaveUp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "# Driver direction: t\n\n## Direction\n\n- control: run\n\n## Items\n\n### I-01 first\n\n- budget: dispatches=3, tokens=1000, bad=x\n\n### I-02 second\n\n- budget: dispatches=1\n";

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn block(n: u32) -> String {
        format!("---\n{FM_MARKER}\nn: {n}\n---\n")
    }

    #[test]
    fn split_frontmatter_table_cases() {
        let marked = format!("---\n{FM_MARKER}\n---\nbody\n");
        let (b, rest) = split_frontmatter(&marked);
        assert_eq!(
            b,
            Some(&marked[..marked.len() - 5]),
            "block includes its closing line"
        );
        assert_eq!(rest, "body\n");

        let crlf = format!("---\r\n{FM_MARKER}\r\n---\r\nbody\r\n");
        let (b, rest) = split_frontmatter(&crlf);
        assert!(b.is_some(), "a CRLF opening with the marker is the tool's");
        assert_eq!(rest, "body\r\n", "the CRLF body is returned byte-exact");

        let human = "---\ntitle: x\n---\n## Direction\n";
        assert_eq!(split_frontmatter(human), (None, human), "no marker: body");

        let no_close = format!("---\n{FM_MARKER}\nbody\n");
        assert_eq!(
            split_frontmatter(&no_close).0,
            None,
            "no closing line: body"
        );

        let unterminated = format!("---\n{FM_MARKER}\n---");
        assert_eq!(
            split_frontmatter(&unterminated).0,
            None,
            "a closing `---` with no newline is not a delimiter line"
        );

        let plain = "# hello\n";
        assert_eq!(split_frontmatter(plain), (None, plain));

        // The marker after the closing line belongs to the body.
        let late = format!("---\nx: 1\n---\n{FM_MARKER}\n");
        assert_eq!(split_frontmatter(&late).0, None, "marker outside the block");

        // Only the FIRST closing line ends the block.
        let two = format!("---\n{FM_MARKER}\n---\nmid\n---\nend\n");
        assert_eq!(split_frontmatter(&two).1, "mid\n---\nend\n");
    }

    #[test]
    fn body_sane_needs_both_headers() {
        assert!(body_sane(BODY));
        assert!(!body_sane("## Direction\n"));
        assert!(!body_sane("## Items\n"));
        assert!(!body_sane(""));
    }

    #[test]
    fn parse_direction_reads_control_items_and_budgets() {
        let info = parse_direction(BODY);
        assert_eq!(info.control.as_deref(), Some("run"));
        assert_eq!(info.items.len(), 2, "items in document order");
        assert_eq!(info.items[0].id, "I-01");
        assert_eq!(info.items[0].budget.get("dispatches"), Some(&3));
        assert_eq!(info.items[0].budget.get("tokens"), Some(&1000));
        assert!(
            !info.items[0].budget.contains_key("bad"),
            "a non-integer budget value is skipped"
        );
        assert_eq!(info.items[1].id, "I-02");
        assert_eq!(info.items[1].budget.get("dispatches"), Some(&1));

        assert_eq!(parse_direction("nothing here"), DirectionInfo::default());
    }

    #[test]
    fn control_words_are_lower_cased_and_a_hold_on_any_line_wins() {
        let body = |line: &str| format!("## Direction\n\n{line}\n\n## Items\n");
        assert_eq!(
            parse_direction(&body("- control:   PaUsE  "))
                .control
                .as_deref(),
            Some("pause")
        );
        assert_eq!(
            parse_direction(&body("  -  CONTROL :stop"))
                .control
                .as_deref(),
            Some("stop")
        );
        // Duplicates: the first word, unless a later line holds the run.
        assert_eq!(
            parse_direction(&body("- control: run\n- control: other"))
                .control
                .as_deref(),
            Some("run")
        );
        assert_eq!(
            parse_direction(&body("- control: run\n- control: Stop\n- control: pause"))
                .control
                .as_deref(),
            Some("stop")
        );
        // A commented-out hold is not a hold.
        assert_eq!(
            parse_direction(&body("- control: run\n<!-- - control: pause -->"))
                .control
                .as_deref(),
            Some("run")
        );
        assert_eq!(control_hold(" Pause\t"), Some("pause"));
        assert_eq!(control_hold("run"), None);
    }

    #[test]
    fn direction_lock_path_is_beside_direction_md() {
        assert_eq!(
            direction_lock_path(Path::new("/r/run")),
            Path::new("/r/run/DIRECTION.lock")
        );
    }

    #[test]
    fn invalid_block_is_refused_before_touching_anything() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        for bad in [
            "",
            "no frontmatter",
            "---\nx: 1\n---\n",
            "---\ngenerated_by: driverctl\n",
        ] {
            assert!(
                matches!(
                    splice_frontmatter(dir.path(), bad),
                    Err(DirectionError::InvalidBlock { .. })
                ),
                "{bad:?} is not a tool block"
            );
        }
        assert_eq!(std::fs::read_dir(dir.path()).expect("read_dir").count(), 0);
    }

    #[test]
    fn sweep_removes_only_old_prefixed_temps() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let old = dir.path().join(format!("{TEMP_PREFIX}1.1"));
        let fresh = dir.path().join(format!("{TEMP_PREFIX}1.2"));
        let other_old = dir.path().join("DIRECTION.md");
        for p in [&old, &fresh, &other_old] {
            std::fs::write(p, "x").expect("write");
        }
        let long_ago = SystemTime::now() - Duration::from_secs(3600);
        for p in [&old, &other_old] {
            std::fs::File::options()
                .write(true)
                .open(p)
                .expect("open")
                .set_modified(long_ago)
                .expect("set_modified");
        }

        let removed = sweep_stale_temps(dir.path(), Duration::from_secs(600)).expect("sweep");
        assert_eq!(removed, 1, "exactly the old prefixed temp goes");
        assert!(!old.exists(), "the stale temp is removed");
        assert!(fresh.exists(), "a recent temp may belong to a live writer");
        assert!(other_old.exists(), "a non-temp file is never touched");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    mod linux {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        fn run_dir_with(contents: &str) -> tempfile::TempDir {
            let dir = tempfile::TempDir::new().expect("temp dir");
            std::fs::write(dir.path().join(DIRECTION_FILE), contents).expect("seed DIRECTION.md");
            dir
        }

        fn read(dir: &tempfile::TempDir) -> String {
            std::fs::read_to_string(dir.path().join(DIRECTION_FILE)).expect("read DIRECTION.md")
        }

        fn no_temps_left(dir: &tempfile::TempDir) -> bool {
            std::fs::read_dir(dir.path())
                .expect("read_dir")
                .filter_map(Result::ok)
                .all(|e| !e.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
        }

        #[test]
        fn splice_prepends_then_replaces_the_tool_block_and_keeps_body_bytes() {
            let dir = run_dir_with(BODY);

            let first = splice_frontmatter(dir.path(), &block(1)).expect("first splice");
            assert_eq!(first.outcome, SpliceOutcome::Ok);
            assert!(
                !first.lock_timed_out,
                "an uncontended lock is not a timeout"
            );
            assert_eq!(
                read(&dir),
                format!("{}{BODY}", block(1)),
                "a first splice prepends the block above the untouched body"
            );

            let second = splice_frontmatter(dir.path(), &block(2)).expect("second splice");
            assert_eq!(second.outcome, SpliceOutcome::Ok);
            let after = read(&dir);
            assert_eq!(
                after.matches(FM_MARKER).count(),
                1,
                "a second splice replaces the block, it never stacks a second one"
            );
            assert_eq!(after, format!("{}{BODY}", block(2)));
            assert_eq!(
                split_frontmatter(&after).1,
                BODY,
                "the bytes after the block equal the original body"
            );
            assert!(
                direction_lock_path(dir.path()).exists(),
                "the splice ran under DIRECTION.lock"
            );
            assert!(no_temps_left(&dir), "no temp survives a successful splice");
        }

        #[test]
        fn insane_body_is_never_written_back() {
            let truncated = "## Direction\n- control: run\n";
            let dir = run_dir_with(truncated);

            let report = splice_frontmatter(dir.path(), &block(1)).expect("splice");

            assert_eq!(report.outcome, SpliceOutcome::SkippedInsaneBody);
            assert_eq!(
                read(&dir),
                truncated,
                "an insane body's bytes are unchanged"
            );
            assert!(no_temps_left(&dir));
        }

        #[test]
        fn missing_direction_is_no_direction_and_creates_nothing() {
            let dir = tempfile::TempDir::new().expect("temp dir");

            let report = splice_frontmatter(dir.path(), &block(1)).expect("splice");

            assert_eq!(report.outcome, SpliceOutcome::NoDirection);
            assert_eq!(
                std::fs::read_dir(dir.path()).expect("read_dir").count(),
                0,
                "no DIRECTION.md, no lock, no temp"
            );
        }

        #[test]
        fn crlf_tool_block_is_replaced_not_duplicated() {
            let crlf_body = BODY.replace('\n', "\r\n");
            let seeded = format!("---\r\n{FM_MARKER}\r\nn: 0\r\n---\r\n{crlf_body}");
            let dir = run_dir_with(&seeded);

            let report = splice_frontmatter(dir.path(), &block(7)).expect("splice");

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            let after = read(&dir);
            assert_eq!(after.matches(FM_MARKER).count(), 1, "one block, not two");
            assert_eq!(
                after,
                format!("{}{crlf_body}", block(7)),
                "one LF block and the CRLF body byte-identical"
            );
        }

        #[test]
        fn unmarked_human_block_is_body() {
            let human = format!("---\ntitle: mine\n---\n{BODY}");
            let dir = run_dir_with(&human);

            let report = splice_frontmatter(dir.path(), &block(1)).expect("splice");

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(
                read(&dir),
                format!("{}{human}", block(1)),
                "the tool block goes above the human's block, which is preserved byte-for-byte"
            );
        }

        /// Land a rename-save of `body` over `DIRECTION.md`, the way an editor does.
        fn rename_save(run_dir: &std::path::Path, body: &str) {
            let tmp = run_dir.join("DIRECTION.md.editor");
            std::fs::write(&tmp, body).expect("editor temp");
            std::fs::rename(&tmp, run_dir.join(DIRECTION_FILE)).expect("editor rename");
        }

        fn save(n: u32) -> String {
            BODY.replace(
                "- control: run",
                &format!("- control: run\n- note: save {n}"),
            )
        }

        /// What a racing test does at a hook point.
        #[derive(Clone, Copy)]
        enum Act {
            Save(u32),
            Unlink,
        }

        /// Install a hook that performs each listed action at the FIRST firing of
        /// its point, then splice once and return the report.
        fn splice_acting(
            dir: &tempfile::TempDir,
            acts: &[(super::super::imp::race_hook::Point, Act)],
        ) -> SpliceReport {
            use super::super::imp::race_hook;
            let run_dir = dir.path().to_path_buf();
            let mut pending: Vec<_> = acts.to_vec();
            race_hook::set(move |point| {
                if let Some(i) = pending.iter().position(|&(p, _)| p == point) {
                    match pending.remove(i).1 {
                        Act::Save(n) => rename_save(&run_dir, &save(n)),
                        Act::Unlink => {
                            std::fs::remove_file(run_dir.join(DIRECTION_FILE))
                                .expect("unlink DIRECTION.md");
                        }
                    }
                }
            });
            let report = splice_frontmatter(dir.path(), &block(1));
            race_hook::clear();
            report.expect("splice")
        }

        /// Install a hook that lands `save(n)` at the FIRST firing of each listed
        /// point, then splice once and return the report.
        fn splice_racing(
            dir: &tempfile::TempDir,
            saves: &[(super::super::imp::race_hook::Point, u32)],
        ) -> SpliceReport {
            let acts: Vec<_> = saves.iter().map(|&(p, n)| (p, Act::Save(n))).collect();
            splice_acting(dir, &acts)
        }

        /// BODY padded with `x` to exactly `len` bytes.
        fn padded_to(len: u64) -> String {
            let mut text = BODY.to_string();
            text.push_str(&"x".repeat(len as usize - text.len()));
            assert_eq!(text.len() as u64, len);
            text
        }

        fn io_detail(result: Result<SpliceReport, DirectionError>) -> String {
            match result {
                Err(DirectionError::Io { detail }) => detail,
                other => panic!("expected an Io error, got {other:?}"),
            }
        }

        /// A `DIRECTION.md` one byte over the cap is refused and left alone.
        #[test]
        fn an_over_cap_direction_md_is_refused_and_left_alone() {
            use crate::state_reader::driver_frontmatter::DIRECTION_READ_MAX_BYTES;
            let seeded = padded_to(DIRECTION_READ_MAX_BYTES + 1);
            let dir = run_dir_with(&seeded);

            let detail = io_detail(splice_frontmatter(dir.path(), &block(1)));
            assert!(detail.contains("larger than 1 MiB"), "{detail}");
            let detail = io_detail(write_body(dir.path(), |b| {
                b.replace("control: run", "control: pause")
            }));
            assert!(detail.contains("larger than 1 MiB"), "{detail}");

            assert_eq!(read(&dir), seeded, "the file is byte-identical");
            assert!(no_temps_left(&dir));
        }

        /// A file at the cap still reads; a splice pushing it past is refused before any temp
        /// exists.
        #[test]
        fn a_write_that_would_pass_the_cap_is_refused_before_any_temp() {
            use crate::state_reader::driver_frontmatter::DIRECTION_READ_MAX_BYTES;
            let seeded = padded_to(DIRECTION_READ_MAX_BYTES);
            let dir = run_dir_with(&seeded);

            let report =
                write_body(dir.path(), |b| b.to_string()).expect("a file at the cap reads");
            assert_eq!(report.outcome, SpliceOutcome::Ok);

            let detail = io_detail(splice_frontmatter(dir.path(), &block(1)));
            assert!(detail.contains("larger than 1 MiB"), "{detail}");
            assert_eq!(read(&dir), seeded, "the file is byte-identical");
            assert!(no_temps_left(&dir));
        }

        /// The give-back exchange finds `DIRECTION.md` unlinked: save 2 must be restored there, not
        /// stranded at a temp.
        #[test]
        fn a_give_back_that_finds_direction_md_unlinked_restores_the_newest_save() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_acting(
                &dir,
                &[
                    (Point::BeforeExchange, Act::Save(1)),
                    (Point::AfterExchange, Act::Save(2)),
                    (Point::BeforeGiveBack, Act::Unlink),
                ],
            );

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(2)));
            assert!(no_temps_left(&dir), "the restored temp is gone");
        }

        /// A file created before the no-replace rename is never overwritten: the loop exchanges
        /// with it and it wins.
        #[test]
        fn a_file_created_before_the_no_replace_restore_is_kept_and_wins() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_acting(
                &dir,
                &[
                    (Point::BeforeExchange, Act::Save(1)),
                    (Point::AfterExchange, Act::Save(2)),
                    (Point::BeforeGiveBack, Act::Unlink),
                    (Point::BeforeRestore, Act::Save(3)),
                ],
            );

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(3)));
            assert!(no_temps_left(&dir));
        }

        /// The exchange back finds `DIRECTION.md` unlinked: save 1 is restored there and the splice
        /// retries on it.
        #[test]
        fn exchange_back_enoent_restores_the_human_save_and_retries() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_acting(
                &dir,
                &[
                    (Point::BeforeExchange, Act::Save(1)),
                    (Point::AfterExchange, Act::Unlink),
                ],
            );

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(1)));
            assert!(no_temps_left(&dir), "the restored temp is gone");
        }

        /// A file created before the no-replace restore is never overwritten: the helper exchanges
        /// with it and save 2 wins.
        #[test]
        fn exchange_back_enoent_keeps_a_file_created_before_the_restore() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_acting(
                &dir,
                &[
                    (Point::BeforeExchange, Act::Save(1)),
                    (Point::AfterExchange, Act::Unlink),
                    (Point::BeforeRestore, Act::Save(2)),
                ],
            );

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(2)));
            assert!(no_temps_left(&dir));
        }

        /// Saves land before the exchange, before the exchange back and right after it: a plain
        /// rename of save 2 would revert save 3, the newest, which must stand.
        #[test]
        fn a_save_landing_right_after_the_exchange_back_is_not_reverted() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_racing(
                &dir,
                &[
                    (Point::BeforeExchange, 1),
                    (Point::AfterExchange, 2),
                    (Point::AfterExchangeBack, 3),
                ],
            );

            let after = read(&dir);
            assert_eq!(
                split_frontmatter(&after).1,
                save(3),
                "the newest rename-save (save 3) must stand; DIRECTION.md is:\n{after}"
            );
            assert_eq!(report.outcome, SpliceOutcome::Ok, "the retry lands");
            assert_eq!(after, format!("{}{}", block(1), save(3)));
            assert!(no_temps_left(&dir), "every superseded file is cleaned up");
        }

        /// A temp name that is already in use may hold a stranded save of an earlier
        /// process with the same pid.
        #[test]
        fn a_file_already_at_the_temp_name_is_not_deleted() {
            use super::super::imp::race_hook::{self, Point};

            let dir = run_dir_with(BODY);
            // The hook learns the temp name of this splice; the counter is shared with
            // other tests, so every name of the next thousand is taken.
            let run_dir = dir.path().to_path_buf();
            let next = std::rc::Rc::new(std::cell::Cell::new(0u64));
            let learned = std::rc::Rc::clone(&next);
            race_hook::set(move |point| {
                if point == Point::BeforeExchange {
                    let name = std::fs::read_dir(&run_dir)
                        .expect("read_dir")
                        .filter_map(|e| e.ok()?.file_name().into_string().ok())
                        .find(|n| n.starts_with(TEMP_PREFIX))
                        .expect("the temp exists");
                    let n = name.rsplit('.').next().and_then(|n| n.parse::<u64>().ok());
                    learned.set(n.expect("a counted name") + 1);
                }
            });
            splice_frontmatter(dir.path(), &block(1)).expect("splice");
            race_hook::clear();
            let names: Vec<PathBuf> = (next.get()..next.get() + 1_000)
                .map(|n| {
                    dir.path()
                        .join(format!("{TEMP_PREFIX}{}.{n}", std::process::id()))
                })
                .collect();
            for name in &names {
                std::fs::write(name, "stranded").expect("write");
            }

            let detail = io_detail(splice_frontmatter(dir.path(), &block(2)));

            assert!(
                detail.contains("could not write a temp file in"),
                "{detail}"
            );
            assert!(names.iter().all(|n| n.exists()), "none was deleted");
        }

        /// A save lands at every give-back round, so none of them settles. The newest
        /// save ends at the temp name and must outlive the sweep of the next launch.
        #[test]
        fn a_save_that_cannot_be_put_back_is_set_aside() {
            use super::super::imp::race_hook::{self, Point};

            let dir = run_dir_with(BODY);
            let run_dir = dir.path().to_path_buf();
            let last = std::rc::Rc::new(std::cell::Cell::new(0));
            let count = std::rc::Rc::clone(&last);
            race_hook::set(move |point| {
                if point == Point::BeforeGiveBack
                    || (point == Point::BeforeExchange && count.get() == 0)
                    || (point == Point::AfterExchange && count.get() == 1)
                {
                    count.set(count.get() + 1);
                    rename_save(&run_dir, &save(count.get()));
                }
            });
            let result = splice_frontmatter(dir.path(), &block(1));
            race_hook::clear();
            let detail = io_detail(result);
            let last = last.get();
            assert!(last > 3, "a save landed at every give-back round");

            assert!(no_temps_left(&dir), "{detail}");
            sweep_stale_temps(dir.path(), Duration::ZERO).expect("sweep");
            let saved: Vec<PathBuf> = std::fs::read_dir(dir.path())
                .expect("read_dir")
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.to_string_lossy().contains("/DIRECTION.md.saved."))
                .collect();
            assert_eq!(saved.len(), 1, "{saved:?}");
            assert_eq!(
                std::fs::read_to_string(&saved[0]).expect("the kept save"),
                save(last)
            );
            assert!(
                detail.contains(&saved[0].display().to_string()),
                "the error names the kept file: {detail}"
            );
            assert_eq!(read(&dir), save(last - 1));
        }

        #[test]
        fn a_taken_set_aside_name_is_not_replaced_and_the_text_warns() {
            let dir = tempfile::TempDir::new().expect("temp dir");
            let temp_name = format!("{TEMP_PREFIX}1.1");
            let temp = dir.path().join(&temp_name);
            let taken = dir.path().join(format!("{SAVED_PREFIX}1.1"));
            std::fs::write(&temp, "newer").expect("write");
            std::fs::write(&taken, "older").expect("write");
            let handle = std::fs::File::open(dir.path()).expect("open the run dir");

            let text = super::super::imp::set_aside(&handle, &temp_name, &temp);

            assert_eq!(std::fs::read_to_string(&taken).expect("read"), "older");
            assert_eq!(std::fs::read_to_string(&temp).expect("read"), "newer");
            assert!(text.contains(&temp.display().to_string()), "{text}");
            assert!(
                text.contains("the next launch of this run deletes"),
                "{text}"
            );
        }

        /// Save 2 lands before the exchange back and is put in place, then the retry builds on it.
        #[test]
        fn a_newer_save_found_at_the_exchange_back_is_put_in_place() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_racing(
                &dir,
                &[(Point::BeforeExchange, 1), (Point::AfterExchange, 2)],
            );

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(2)));
            assert!(no_temps_left(&dir));
        }

        /// Save 1 lands between the read and the exchange, is given back, and the retry builds on
        /// it.
        #[test]
        fn a_save_landing_before_the_exchange_is_given_back_and_built_on() {
            use super::super::imp::race_hook::Point;

            let dir = run_dir_with(BODY);
            let report = splice_racing(&dir, &[(Point::BeforeExchange, 1)]);

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{}", block(1), save(1)));
            assert!(no_temps_left(&dir));
        }

        #[test]
        fn file_mode_is_kept() {
            let dir = run_dir_with(BODY);
            let path = dir.path().join(DIRECTION_FILE);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("chmod 600");

            splice_frontmatter(dir.path(), &block(1)).expect("splice");

            let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(mode, 0o600, "the original mode survives the exchange");
        }

        #[test]
        fn write_body_keeps_the_tool_block_verbatim() {
            let dir = run_dir_with(&format!("{}{BODY}", block(4)));

            let report = write_body(dir.path(), |old| {
                old.replace("control: run", "control: pause")
            })
            .expect("write_body");

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            let after = read(&dir);
            assert!(
                after.starts_with(&block(4)),
                "the tool block is byte-identical"
            );
            assert!(after.contains("- control: pause"), "the edit landed");
            assert_eq!(after.matches(FM_MARKER).count(), 1);
        }

        #[test]
        fn write_body_leaves_the_file_alone_when_the_body_is_unchanged() {
            use std::os::unix::fs::MetadataExt;
            let seeded = format!("{}{BODY}", block(4));
            let dir = run_dir_with(&seeded);
            let path = dir.path().join(DIRECTION_FILE);
            let before = std::fs::metadata(&path).expect("stat");

            let report = write_body(dir.path(), |live| live.to_string()).expect("write_body");

            assert_eq!(report.outcome, SpliceOutcome::Ok);
            let after = std::fs::metadata(&path).expect("stat");
            assert_eq!(
                after.ino(),
                before.ino(),
                "same inode: nothing was exchanged"
            );
            assert_eq!(after.modified().unwrap(), before.modified().unwrap());
            assert_eq!(read(&dir), seeded);
            assert!(no_temps_left(&dir), "no .DIRECTION.md.fm.* temp was made");
        }

        #[test]
        fn write_body_refuses_an_insane_body() {
            let seeded = format!("{}{BODY}", block(4));
            let dir = run_dir_with(&seeded);

            let result = write_body(dir.path(), |_| "wiped\n".to_string());

            assert_eq!(result, Err(DirectionError::InsaneNewBody));
            assert_eq!(read(&dir), seeded, "nothing is written for an insane body");
            assert!(no_temps_left(&dir));
        }

        #[test]
        fn a_held_direction_lock_times_out_and_the_splice_still_lands() {
            let dir = run_dir_with(BODY);
            let _held = direction_lock(dir.path()).expect("the test takes the lock first");

            let report = splice_frontmatter(dir.path(), &block(1)).expect("splice");

            assert!(
                report.lock_timed_out,
                "D-20: a timeout is reported, not hidden"
            );
            assert_eq!(report.outcome, SpliceOutcome::Ok);
            assert_eq!(read(&dir), format!("{}{BODY}", block(1)));
        }
    }
}
