//! The single-execution lock: one driver per project, enforced by the kernel.
//!
//! This module is declared `#[cfg(unix)]` by its parent, so it carries no inner
//! attribute of its own — the portable surface lives in
//! [`crate::driver`](super) and only the implementation is gated (D-05).
//!
//! It is the **first and only file locking in this repository**. There is no
//! `nix`, no `libc`, no `fs4`, no `fs2` and no other `flock` anywhere in `src/`;
//! `NamedTempFile` + `persist` was the only on-disk concurrency primitive that
//! existed before this file. So there is no local idiom to follow, and the seven
//! facts below are each a way the naive version silently fails.
//!
//! 1. **It is `flock(2)`, never a PID file and never an in-memory flag (D-19).**
//!    An advisory lock is process-death-safe: the kernel releases it when the
//!    last descriptor referring to that open file description closes, *including*
//!    when the holder is `SIGKILL`ed. A PID file survives its owner and then
//!    either refuses forever or has to guess whether a recycled pid is the same
//!    process. An in-memory flag in the TUI is worse still, because the TUI is
//!    the process that is *expected* to exit while the run continues.
//! 2. **The driver acquires it, in its own process, after exec (D-20.1).** Not
//!    the TUI. The TUI can exit; the lock must not.
//! 3. **The descriptor is held for the run's duration (D-20.2).** `flock` is per
//!    *open file description*, so dropping the [`std::fs::File`] releases the
//!    lock — which is why [`acquire_at`] returns a guard that owns the file rather
//!    than a `()` that would release before it returned, and why [`RunLock`]
//!    must be stored in the driver's run state and not in a local that falls out
//!    of scope. Rust opens files `O_CLOEXEC`, so the descriptor is **not**
//!    inherited by the spawned agent; if it were, the lock would outlive a
//!    `SIGKILL`ed driver for as long as its grandchildren lived, and fact 1
//!    would quietly stop being true. `O_CLOEXEC` closes the copy at the child's
//!    exec, though, not before: between a fork and that exec (any thread's
//!    spawn) the forked child holds a copy of every descriptor, the [`RunLock`]'s
//!    included, so the lock outlives a drop until that child execs. Readers that
//!    must see a release wait for it: `stop` polls, `recycle` treats anything but
//!    `Free` as busy, acquirers retry (fact 7), and tests use `probe_after_release`.
//! 4. **The loser opens read-only and never truncates (D-20.3).** An `O_TRUNC`
//!    on the losing path destroys the very information it came to read. A
//!    partial or empty read is reported as held by an *unknown* run and never as
//!    *not held*, because the alternative converts a lost race into a second
//!    concurrent run — see [`crate::error::LockError::HeldByUnknownRun`].
//! 5. **The acquire is non-blocking (D-20.4).** A blocking acquire turns a
//!    duplicate start into a hang, and a hang is the failure mode a user cannot
//!    diagnose. There is exactly one operation used here and it is
//!    [`FlockOperation::NonBlockingLockExclusive`] per *attempt* — see fact 7 for
//!    why an acquirer may nonetheless make several bounded attempts.
//! 6. **Readers probe with `LOCK_SH` (D-20, 27-RESEARCH E3).** A liveness probe
//!    that took `LOCK_EX` would make two concurrent readers see each other as a
//!    holder. [`probe_at`] opens read-only (never creating the file) and takes
//!    [`FlockOperation::NonBlockingLockShared`], so any number of readers agree
//!    the file is free while an exclusive holder still shows as held. That open is
//!    the guarded one every lock-file open in this module shares (`O_NOFOLLOW |
//!    O_NONBLOCK`, a single-link regular file checked on the handle), so a symlink,
//!    hard link or FIFO planted at the name is `Unknown`, not a hang and not a
//!    verdict from a file the run does not own.
//! 7. **The acquirer retries for a bounded budget (D-20, 27-RESEARCH E6).** A
//!    probe's shared hold is momentary but real: an acquirer that happens to land
//!    inside it would be refused and report a false "already running" naming a
//!    stale pgid. [`acquire_at_with_retry`] therefore re-attempts with a
//!    doubling, capped backoff until a budget elapses. Each attempt is still
//!    non-blocking and the loop is bounded, so it never hangs; a real holder is
//!    still refused, just after the budget instead of instantly.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{flock, FlockOperation};
use serde::{Deserialize, Serialize};

use crate::error::LockError;

/// The per-RUN lock file's name inside a run directory (D-20).
///
/// A run directory's `launcher.lock` guards one launcher. (Until Phase 31 a
/// per-project `run.lock` under `.planning/meta-manager/runs/` guarded the legacy
/// `drive`; that file is no longer written or read, and an old one is left on
/// disk untouched.)
pub const RUN_LOCK_FILE: &str = "launcher.lock";

/// How long [`acquire_at_with_retry`] keeps trying before it reports the refusal.
///
/// `[inferred — audit]`: 500 ms. The worst measured probe-induced refusal window
/// was 63 ms (27-RESEARCH E6), so 500 ms covers it by a wide margin while a real
/// holder is still reported within half a second.
pub const ACQUIRE_RETRY_BUDGET: Duration = Duration::from_millis(500);

/// Where a run directory's launcher lock lives (D-20).
pub fn run_lock_path(run_dir: &Path) -> PathBuf {
    run_dir.join(RUN_LOCK_FILE)
}

/// Who holds the lock, as the holder itself recorded it.
///
/// **Advisory metadata only, and it must never be promoted to an authority.**
/// The kernel's `flock` is the enforcement; this record exists so a loser can
/// answer *which* run holds the lock, which is the entire content of this
/// phase's success criterion #5. A forged or hand-edited record can change the
/// refusal *message* and can never grant a second lock, so the worst outcome of
/// tampering is a misleading string (T-17-08).
///
/// Serialised as pretty JSON, by the same argument
/// the legacy journal writer made for `run.json`: it is a document read by a
/// human at least as often as by the program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockHolder {
    /// The holding run's id.
    pub run_id: String,
    /// The holding driver's process group id. Equal to its pid, because
    /// `setpgid(0, 0)` ran at run entry (D-04).
    pub pgid: u32,
    /// When the lock was acquired, RFC3339 to second precision.
    pub started_at: String,
}

/// An acquired lock, alive while this value is, and after a drop until any child
/// forked in the meantime has exec'd (fact 3).
///
/// **This type exists because of D-20.2 and for no other reason.** `flock` is
/// per open file description: the lock lasts until the last descriptor for that
/// description closes. A function that locked and returned `()` would release
/// the lock before it returned, and a guard bound to a local that falls out of
/// scope is the same bug one line later. The guard must be stored in the
/// launcher's run state (`launcher::run`).
///
/// There is deliberately **no `impl Drop`**. Closing the descriptor is what
/// releases the lock and the kernel does that when the [`File`] is dropped; an
/// explicit unlock would add a second release path with no third property to
/// buy, and two release paths for one resource is how a release comes to happen
/// twice or not at all. Please do not add one.
pub struct RunLock {
    /// The held descriptor. **Its job is to stay open**: the lock is alive for
    /// as long as this file is open (and any forked child's copy, fact 3), so
    /// this field is the mechanism rather than bookkeeping. The only thing read from it is its identity
    /// ([`RunLock::is_at`]). It is not renamed to `_file`, because an underscore
    /// reads as "leftover" and would invite the next reader to delete it.
    file: File,
    /// The record this run wrote into the lock file after winning.
    holder: LockHolder,
}

impl RunLock {
    /// What this lock's own file says about it.
    pub fn holder(&self) -> &LockHolder {
        &self.holder
    }

    /// Whether the descriptor this lock holds is the file `path` names right now:
    /// the same device and inode. `false` when the path is absent, is another
    /// file (it was unlinked and recreated) or cannot be inspected. A holder that
    /// unlinks its lock file asks this first, so it never removes somebody
    /// else's (quick 261103-pd7, D-05).
    pub fn is_at(&self, path: &Path) -> bool {
        let (Ok(held), Ok(named)) = (self.file.metadata(), std::fs::symlink_metadata(path)) else {
            return false;
        };
        held.dev() == named.dev() && held.ino() == named.ino()
    }
}

/// The largest holder record [`read_holder_at`] will read (27-REVIEW WR-04).
///
/// A record is a three-field JSON document of under 200 bytes, so anything larger
/// is not one and reads as no holder.
const HOLDER_READ_MAX_BYTES: u64 = 4096;

/// Open a lock file: never follow a link, never block, and check the type on the
/// open handle. The one open every function in this module uses.
///
/// `options` carries the caller's intent (read-only for a probe; create, read and
/// write for an acquire); this adds `O_NOFOLLOW | O_NONBLOCK`.
///
/// * `O_NOFOLLOW` makes a symlink at the name (live or dangling) fail with ELOOP
///   instead of being truncated, chmodded, created through or read through. Read
///   through, a symlink to a lock held elsewhere would answer a liveness question
///   from a file the run does not own.
/// * `O_NONBLOCK` keeps a planted FIFO from parking the caller in `open`; it does
///   nothing to a regular file, so the `flock` that follows is still the one
///   non-blocking operation.
/// * The type check runs on the **open handle**, before anything can touch the
///   file. A name that is not a regular file is [`std::io::ErrorKind::InvalidData`]
///   "is not a regular file" (a symlink says "is a symbolic link, not a regular
///   file"). A hard link is a regular file, so only the link count stops a
///   truncate through one hitting a user's file, and a probe from reading a foreign
///   inode: more or fewer than one link is `InvalidData` "has N hard links, not
///   exactly one" [inferred — cleanup 2026-10-28]. A link added after this check
///   only aliases the inode this process opened; the danger is a pre-planted one.
///
/// A missing name (`NotFound`) and every other errno pass through untouched
/// (30-REVIEW WR-08, quick 261028-n0z; extended to the read side by quick
/// 261028-t3d).
fn open_lock_file(path: &Path, options: &mut OpenOptions) -> std::io::Result<File> {
    let flags = rustix::fs::OFlags::NOFOLLOW.bits() | rustix::fs::OFlags::NONBLOCK.bits();
    let custom = i32::try_from(flags)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid open flags"))?;
    let file = options.custom_flags(custom).open(path).map_err(|err| {
        if err.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{} is a symbolic link, not a regular file", path.display()),
            )
        } else {
            err
        }
    })?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if meta.nlink() != 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} has {} hard links, not exactly one",
                path.display(),
                meta.nlink()
            ),
        ));
    }
    Ok(file)
}

/// Create the lock file at `path` if it is absent, through the same guarded open
/// as [`acquire_at`] (27-REVIEW WR-03).
///
/// The one create path `driverctl serve` and `driver launch` use for
/// `DIRECTION.lock`: it never truncates, never follows a link and never blocks. A
/// symlink (live or dangling), a hard link, a FIFO or a directory at the name is
/// [`std::io::ErrorKind::InvalidData`], and a dangling link's target is never
/// created.
///
/// The open is read+write rather than write-only on purpose: a write-only
/// nonblocking open of a reader-less FIFO fails with ENXIO, while read+write
/// reaches the type check and names the problem [inferred — cleanup 2026-10-28].
pub fn ensure_lock_file(path: &Path) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    open_lock_file(path, &mut options).map(drop)
}

/// Take the lock at `path`, or say who has it: one non-blocking attempt, no retry.
///
/// The order of the body is the decision:
///
/// 1. Open the lock path read-write, creating it if absent, and **never** with
///    truncate. Truncating on open would destroy the holder's record the moment
///    a second process merely *tried*; forbidding truncate-on-open on both the
///    winning and the losing path is cheaper than remembering which is which.
///    The open also carries `O_NOFOLLOW | O_NONBLOCK`, and the handle must be a
///    regular file with exactly one link before anything else happens: a symlink,
///    a FIFO or a hard link planted at the name is
///    [`LockError::Unavailable`] and is never truncated, chmodded or created
///    through (30-REVIEW WR-08, quick 261028-n0z). Every open of a lock file in
///    this module ([`acquire_at`], [`ensure_lock_file`], [`probe_at`] and
///    [`read_holder_at`]) goes through the one private `open_lock_file`, so
///    `launcher.lock` and `DIRECTION.lock` get the same protection on the write
///    side and the read side alike (27-REVIEW WR-03 and WR-04, 30-REVIEW WR-11,
///    31-REVIEW WR-01, quick 261028-t3d).
/// 2. `flock` with the **non-blocking** exclusive operation. A blocking acquire
///    is explicitly wrong here: it would turn a duplicate start into a hang
///    (D-20.4). On `EWOULDBLOCK` the losing path reads the holder's record and
///    reports it; any other errno is a real I/O fault and is reported as such.
/// 3. Only **after** winning, write the holder record.
/// 4. Return the guard holding the descriptor.
///
/// The caller owns making sure the directory exists.
pub fn acquire_at(path: &Path, run_id: &str, pgid: u32) -> Result<RunLock, LockError> {
    // `.truncate(false)` is written out rather than omitted: it is the explicit
    // form of "never `.truncate(true)` here" (step 1 above), and clippy's
    // `suspicious_open_options` asks for a truncate decision beside `create`
    // anyway — so the one place the answer matters states it.
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    let mut file = open_lock_file(path, &mut options).map_err(|err| {
        if err.kind() == std::io::ErrorKind::InvalidData {
            // One of the three refusal details `open_lock_file` words: a symbolic
            // link, not a regular file, or N hard links.
            LockError::Unavailable {
                detail: err.to_string(),
            }
        } else {
            LockError::Unavailable {
                detail: format!("could not open {}: {err}", path.display()),
            }
        }
    })?;

    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => {}
        // The one errno that means "somebody else has it". `EAGAIN` is the same
        // value as `EWOULDBLOCK` on every platform this binary targets; rustix
        // spells the constant the way `flock(2)` documents it.
        Err(errno) if errno == rustix::io::Errno::WOULDBLOCK => {
            return Err(match read_holder_at(path) {
                Some(holder) => LockError::HeldBy {
                    run_id: holder.run_id,
                    pgid: holder.pgid,
                    started_at: holder.started_at,
                },
                // Held, with an unreadable record. Never "not held" (D-20.3).
                None => LockError::HeldByUnknownRun,
            });
        }
        Err(errno) => {
            return Err(LockError::Unavailable {
                detail: format!("flock on {} failed: {errno}", path.display()),
            });
        }
    }

    let holder = LockHolder {
        run_id: run_id.to_string(),
        pgid,
        started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };

    // Truncate-then-write **through the descriptor already held**. This looks
    // like opening with truncate and is not the same act: the lock is already
    // ours and no other process's record is being destroyed, only our own
    // predecessor's stale bytes.
    //
    // And emphatically NOT a temp file plus `persist`, which is the idiom
    // `write_run_record` uses two modules away and the single most likely way a
    // reader of it gets this wrong: a rename replaces the *inode*, so the lock
    // this process holds would go on protecting a file nobody can see while the
    // path it names is unlocked — silently handing the lock away.
    write_holder(&mut file, &holder).map_err(|err| LockError::Unavailable {
        detail: format!(
            "could not record the lock holder in {}: {err}",
            path.display()
        ),
    })?;

    Ok(RunLock { file, holder })
}

/// Replace the lock file's contents with `holder`, in place.
fn write_holder(file: &mut File, holder: &LockHolder) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(holder)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

    file.set_len(0)?;
    file.rewind()?;
    file.write_all(json.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()?;

    // 0644 for the same reason `write_run_record` sets it: the loser may be a
    // different uid on the same host — a container mount, a shared CI runner —
    // and the one file whose whole purpose is being read by somebody else must
    // be readable by them.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
    }

    Ok(())
}

/// Read whoever wrote the lock file last, for a caller that just lost the race.
///
/// **This function never opens for writing and never truncates.** It is the
/// losing path, and an `O_TRUNC` here would destroy the very information it came
/// to read (D-20.3) — after which every subsequent loser would be told the
/// holder is unknown.
///
/// The open is [`open_lock_file`]'s read-only form (27-REVIEW WR-04, 30-REVIEW
/// WR-11, 31-REVIEW WR-01, quick 261028-t3d): a symlink, a hard link, a FIFO or a
/// directory at the name reads as `None` without blocking, and a record over
/// [`HOLDER_READ_MAX_BYTES`] is not a record. A holder record names the pgid
/// `driver stop` signals, so a file outside the run directory must not be able to
/// supply one.
///
/// Every failure — an absent file, an empty file, a short read, invalid JSON —
/// answers `None`. The **caller** turns `None` into
/// [`LockError::HeldByUnknownRun`], never into "not held": this function
/// answers "who", and the kernel has already answered "whether".
pub fn read_holder_at(path: &Path) -> Option<LockHolder> {
    let file = open_lock_file(path, OpenOptions::new().read(true)).ok()?;
    let mut raw = String::new();
    file.take(HOLDER_READ_MAX_BYTES + 1)
        .read_to_string(&mut raw)
        .ok()?;
    if raw.len() as u64 > HOLDER_READ_MAX_BYTES || raw.trim().is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

/// [`acquire_at`] with a bounded retry (fact 7, D-20).
///
/// Re-attempts on `HeldBy` / `HeldByUnknownRun` with a sleep that starts at 1 ms,
/// doubles, and is capped at 50 ms per sleep, until `budget` has elapsed; the
/// last refusal is then returned. `Unavailable` is a real fault and returns
/// immediately. Always makes at least one attempt, even for a zero budget.
pub fn acquire_at_with_retry(
    path: &Path,
    run_id: &str,
    pgid: u32,
    budget: Duration,
) -> Result<RunLock, LockError> {
    const MAX_SLEEP: Duration = Duration::from_millis(50);
    let started = Instant::now();
    let mut sleep = Duration::from_millis(1);
    loop {
        match acquire_at(path, run_id, pgid) {
            Ok(lock) => return Ok(lock),
            Err(refusal @ (LockError::HeldBy { .. } | LockError::HeldByUnknownRun)) => {
                let elapsed = started.elapsed();
                if elapsed >= budget {
                    return Err(refusal);
                }
                // Never sleep past the budget: the caller's bound is a bound.
                #[cfg(test)]
                RETRY_SLEEPS.with(|sleeps| sleeps.set(sleeps.get() + 1));
                std::thread::sleep(sleep.min(budget - elapsed));
                sleep = (sleep * 2).min(MAX_SLEEP);
            }
            Err(other) => return Err(other),
        }
    }
}

/// What a read-only probe of a lock file found.
///
/// Carries the same posture as [`crate::driver::liveness::Liveness`]: `Unknown`
/// is an honest "could not tell" and **is never a synonym for `Free`**. A caller
/// that cannot distinguish `Unknown` from `Free` has converted an I/O fault into
/// a claim that nothing is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockProbe {
    /// An exclusive holder is alive.
    Held,
    /// The file exists and nothing holds it exclusively.
    Free,
    /// The file does not exist (the probe never creates it).
    Absent,
    /// The probe could not tell; carries the errno that stopped it.
    Unknown(rustix::io::Errno),
}

/// Probe whether `path` is exclusively held, without ever disturbing it (fact 6).
///
/// The open is [`open_lock_file`]'s read-only form, so it never creates the file
/// and `NotFound` is `Absent`. A symlink, a hard link, a FIFO or a directory at the
/// name is `Unknown(EINVAL)`: never `Free`, and never `Held` on the strength of a
/// foreign inode and without blocking (27-REVIEW WR-04, 30-REVIEW WR-11, 31-REVIEW
/// WR-01, quick 261028-t3d). A `LOCK_SH | LOCK_NB` that succeeds means `Free` (the
/// shared lock is released when the `File` drops at the end of this function, but a
/// child forked during the probe holds that shared lock until its exec, which is one
/// source of the probe-induced refusals that fact 7 retries through);
/// `EWOULDBLOCK` means `Held`; any other errno means `Unknown`.
pub fn probe_at(path: &Path) -> LockProbe {
    let file = match open_lock_file(path, OpenOptions::new().read(true)) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return LockProbe::Absent,
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
            return LockProbe::Unknown(rustix::io::Errno::INVAL)
        }
        Err(err) => {
            return LockProbe::Unknown(
                rustix::io::Errno::from_io_error(&err).unwrap_or(rustix::io::Errno::IO),
            )
        }
    };
    match flock(&file, FlockOperation::NonBlockingLockShared) {
        Ok(()) => LockProbe::Free,
        Err(errno) if errno == rustix::io::Errno::WOULDBLOCK => LockProbe::Held,
        Err(errno) => LockProbe::Unknown(errno),
    }
}

/// How long [`probe_after_release`] and the tests' acquires wait out a sibling
/// test thread's forked child (fact 3). A hang bound, not a timing expectation.
#[cfg(test)]
pub(crate) const FORK_WINDOW_BUDGET: Duration = Duration::from_secs(30);

/// [`probe_at`], but waits out the fork-to-exec window after a release (test-only).
///
/// When a sibling test thread spawns a process, the forked child gets a copy of
/// every descriptor the test process has open, a just-dropped [`RunLock`]'s
/// included. `O_CLOEXEC` closes that copy at the child's exec and not before, and
/// `flock` state belongs to the open file description, so a guard dropped inside
/// that window stays held until the child execs. This polls every 25 ms while the
/// probe reads `Held`, until [`FORK_WINDOW_BUDGET`] has elapsed since the first
/// probe.
///
/// Only `Held` is retried: `Free`, `Absent` and `Unknown` return on the first
/// probe, and a lock that never releases still comes back `Held` after the
/// budget. It is test-only; production readers already tolerate the window
/// (fact 3).
#[cfg(test)]
pub(crate) fn probe_after_release(path: &Path) -> LockProbe {
    let started = Instant::now();
    loop {
        let probe = probe_at(path);
        if probe != LockProbe::Held || started.elapsed() >= FORK_WINDOW_BUDGET {
            return probe;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[cfg(test)]
thread_local! {
    /// Retry sleeps taken by this thread in [`acquire_at_with_retry`], so a test can
    /// tell a refusal at once from a waited refusal.
    pub(crate) static RETRY_SLEEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_holder_record_round_trips_through_the_lock_file() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());

        let lock = acquire_at(&path, "2026-07-29T12-00-00Z-a3f9", 4242)
            .expect("an uncontended acquire succeeds");

        assert_eq!(lock.holder().run_id, "2026-07-29T12-00-00Z-a3f9");
        assert_eq!(lock.holder().pgid, 4242);

        let read_back = read_holder_at(&path).expect("the record the winner wrote is readable");
        assert_eq!(
            &read_back,
            lock.holder(),
            "a loser must read back exactly what the winner recorded — that record IS \
             the answer to \"which run holds the lock\""
        );
    }

    #[test]
    fn is_at_follows_the_inode_not_the_name() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        let lock = acquire_at(&path, "r", 1).expect("acquire");
        assert!(lock.is_at(&path), "right after the acquire");

        std::fs::remove_file(&path).expect("unlink");
        assert!(!lock.is_at(&path), "an absent path is not the held file");

        std::fs::write(&path, b"").expect("recreate");
        assert!(
            !lock.is_at(&path),
            "a recreated file is another inode, so it is not ours to unlink"
        );
    }

    #[test]
    fn an_empty_lock_file_reads_as_an_unknown_holder_not_as_unheld() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        std::fs::write(&path, b"").expect("an empty lock file");

        // There is a real window in which the lock is held and the file is still
        // empty: the holder writes its record in a second step after winning.
        // `None` here becomes `HeldByUnknownRun` at the call site, never "not
        // held" — that mapping is what stops a lost race becoming a second run.
        assert_eq!(
            read_holder_at(&path),
            None,
            "an empty record yields no holder identity"
        );
    }

    #[test]
    fn a_truncated_holder_record_reads_as_an_unknown_holder_not_as_unheld() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        // A deliberately truncated prefix of a real record — the shape a
        // half-completed write leaves behind.
        std::fs::write(
            &path,
            b"{\n  \"run_id\": \"2026-07-29T12-00-00Z-a3f9\",\n  \"pg",
        )
        .expect("a truncated lock file");

        assert_eq!(
            read_holder_at(&path),
            None,
            "a partial record parses as no holder, and the caller reports it as held \
             by an unknown run (D-20.3)"
        );
    }

    #[test]
    fn probe_at_reports_absent_free_and_held() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());

        assert_eq!(
            probe_at(&path),
            LockProbe::Absent,
            "a probe must report a missing file as Absent and must not create it"
        );
        assert!(!path.exists(), "probing never creates the lock file");

        std::fs::write(&path, b"").expect("an unheld lock file");
        assert_eq!(probe_at(&path), LockProbe::Free, "an unheld file is Free");

        // A sibling test's forked child can still hold the Free probe's shared
        // lock; acquirers retry through that by contract (fact 7).
        let guard =
            acquire_at_with_retry(&path, "r1", 1, FORK_WINDOW_BUDGET).expect("uncontended acquire");
        assert_eq!(
            probe_at(&path),
            LockProbe::Held,
            "a live exclusive holder must show as Held"
        );
        drop(guard);
        // A sibling test's forked child can hold the guard's descriptor until its exec.
        assert_eq!(
            probe_after_release(&path),
            LockProbe::Free,
            "dropping the guard releases the lock"
        );
    }

    #[test]
    fn run_lock_path_names_launcher_lock() {
        assert_eq!(
            run_lock_path(Path::new("/r/run-1")),
            Path::new("/r/run-1/launcher.lock")
        );
    }

    /// A sentinel file (mode 0600) in its own temp dir, holding `sentinel\n`.
    fn sentinel_in(dir: &tempfile::TempDir, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.path().join(name);
        std::fs::write(&path, b"sentinel\n").expect("sentinel");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod 600");
        path
    }

    fn assert_sentinel_untouched(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::read(path).expect("read sentinel"),
            b"sentinel\n",
            "the sentinel keeps its bytes"
        );
        let mode = std::fs::metadata(path).expect("stat").permissions().mode() & 0o7777;
        assert_eq!(mode, 0o600, "the sentinel keeps its mode");
    }

    fn unavailable_detail(result: Result<RunLock, LockError>) -> String {
        match result {
            Err(LockError::Unavailable { detail }) => detail,
            Err(other) => panic!("expected Unavailable, got {other:?}"),
            Ok(_) => panic!("expected Unavailable, but the lock was taken"),
        }
    }

    /// WR-08: a symlink at the lock path is never followed.
    #[test]
    fn a_symlinked_lock_path_is_refused_and_its_target_is_untouched() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let other = tempfile::TempDir::new().expect("sentinel dir");
        let sentinel = sentinel_in(&other, "sentinel");
        let path = run_lock_path(dir.path());
        std::os::unix::fs::symlink(&sentinel, &path).expect("symlink");

        let detail = unavailable_detail(acquire_at(&path, "r1", 1));

        assert!(detail.contains("not a regular file"), "detail: {detail}");
        assert_sentinel_untouched(&sentinel);
    }

    /// WR-08: O_CREAT must not create a dangling symlink's target.
    #[test]
    fn a_dangling_symlinked_lock_path_creates_nothing() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let other = tempfile::TempDir::new().expect("target dir");
        let target = other.path().join("never-created");
        let path = run_lock_path(dir.path());
        std::os::unix::fs::symlink(&target, &path).expect("symlink");

        unavailable_detail(acquire_at(&path, "r1", 1));

        assert!(!target.exists(), "the dangling target is never created");
    }

    /// WR-08 [inferred, cleanup 2026-10-28]: a hard link is a regular file, so
    /// only the link count stops `set_len(0)` truncating the user's file.
    #[test]
    fn a_hard_linked_lock_file_is_refused_and_its_other_name_is_untouched() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let other = tempfile::TempDir::new().expect("sentinel dir");
        let sentinel = sentinel_in(&other, "sentinel");
        let path = run_lock_path(dir.path());
        std::fs::hard_link(&sentinel, &path).expect("hard link");

        let detail = unavailable_detail(acquire_at(&path, "r1", 1));

        assert!(detail.contains("link"), "detail names the links: {detail}");
        assert_sentinel_untouched(&sentinel);
    }

    /// 27-REVIEW WR-03: `ensure_lock_file` creates a missing file and never
    /// truncates an existing one.
    #[test]
    fn ensure_lock_file_creates_a_missing_file_and_never_truncates_an_existing_one() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("DIRECTION.lock");

        ensure_lock_file(&path).expect("a missing file is created");
        assert!(path.is_file(), "created as a regular file");
        assert_eq!(std::fs::read(&path).expect("read"), b"", "created empty");

        std::fs::write(&path, b"keep me\n").expect("write");
        ensure_lock_file(&path).expect("an existing file is accepted");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            b"keep me\n",
            "an existing file's bytes are left alone"
        );
    }

    /// 27-REVIEW WR-03: no link is followed or written through.
    #[test]
    fn ensure_lock_file_refuses_symlinks_and_hard_links_and_leaves_their_targets_alone() {
        let kind_and_message = |result: std::io::Result<()>| match result {
            Err(err) => (err.kind(), err.to_string()),
            Ok(()) => panic!("expected a refusal, but the file was accepted"),
        };

        let other = tempfile::TempDir::new().expect("sentinel dir");
        let sentinel = sentinel_in(&other, "sentinel");

        let dir = tempfile::TempDir::new().expect("temp dir");
        let live = dir.path().join("live");
        std::os::unix::fs::symlink(&sentinel, &live).expect("symlink");
        let (kind, message) = kind_and_message(ensure_lock_file(&live));
        assert_eq!(kind, std::io::ErrorKind::InvalidData);
        assert!(message.contains("not a regular file"), "message: {message}");
        assert_sentinel_untouched(&sentinel);

        let target = other.path().join("never-created");
        let dangling = dir.path().join("dangling");
        std::os::unix::fs::symlink(&target, &dangling).expect("symlink");
        let (kind, _) = kind_and_message(ensure_lock_file(&dangling));
        assert_eq!(kind, std::io::ErrorKind::InvalidData);
        assert!(!target.exists(), "the dangling target is never created");

        let linked = dir.path().join("linked");
        std::fs::hard_link(&sentinel, &linked).expect("hard link");
        let (kind, message) = kind_and_message(ensure_lock_file(&linked));
        assert_eq!(kind, std::io::ErrorKind::InvalidData);
        assert!(
            message.contains("link"),
            "message names the links: {message}"
        );
        assert_sentinel_untouched(&sentinel);
    }

    /// 27-REVIEW WR-03: a FIFO is refused as not a regular file, without blocking.
    #[cfg(target_os = "linux")]
    #[test]
    fn ensure_lock_file_refuses_a_fifo_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = dir.path().join("DIRECTION.lock");
        mkfifo(&path);

        let err = within_5s(move || ensure_lock_file(&path)).expect_err("a FIFO is refused");

        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(
            err.to_string().contains("not a regular file"),
            "message: {err}"
        );
    }

    /// WR-08: a FIFO is refused as not a regular file, without blocking.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_at_the_lock_path_is_refused_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        mkfifo(&path);

        let detail = unavailable_detail(within_5s(move || acquire_at(&path, "r1", 1)));

        assert!(detail.contains("not a regular file"), "detail: {detail}");
    }

    /// 27-REVIEW WR-04, 30-REVIEW WR-11, 31-REVIEW WR-01: a symlink to a lock that
    /// is HELD elsewhere must not make this run's lock read as Held.
    #[test]
    fn probe_at_reads_a_symlink_to_a_held_lock_as_unknown_not_held() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let other = tempfile::TempDir::new().expect("target dir");
        let target = run_lock_path(other.path());
        let _guard = acquire_at(&target, "r1", 1).expect("the target lock is held");
        let path = run_lock_path(dir.path());
        std::os::unix::fs::symlink(&target, &path).expect("symlink");

        assert_eq!(
            probe_at(&path),
            LockProbe::Unknown(rustix::io::Errno::INVAL),
            "a link is never followed, so it is neither Held nor Free"
        );
    }

    /// A hard link is a regular file, so only the link count refuses it.
    #[test]
    fn probe_at_reads_a_hard_linked_lock_file_as_unknown() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let other = tempfile::TempDir::new().expect("sentinel dir");
        let sentinel = sentinel_in(&other, "sentinel");
        let path = run_lock_path(dir.path());
        std::fs::hard_link(&sentinel, &path).expect("hard link");

        assert_eq!(
            probe_at(&path),
            LockProbe::Unknown(rustix::io::Errno::INVAL)
        );
        assert_sentinel_untouched(&sentinel);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn probe_at_reads_a_fifo_as_unknown_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        mkfifo(&path);

        assert_eq!(
            within_5s(move || probe_at(&path)),
            LockProbe::Unknown(rustix::io::Errno::INVAL)
        );
    }

    #[test]
    fn read_holder_at_refuses_a_symlink_or_hard_link_to_a_valid_record() {
        let other = tempfile::TempDir::new().expect("record dir");
        let record = run_lock_path(other.path());
        drop(acquire_at(&record, "r1", 4242).expect("a real record"));
        assert!(
            read_holder_at(&record).is_some(),
            "the record stays on disk after the guard drops"
        );

        let dir = tempfile::TempDir::new().expect("temp dir");
        let symlinked = dir.path().join("symlinked.lock");
        std::os::unix::fs::symlink(&record, &symlinked).expect("symlink");
        assert_eq!(
            read_holder_at(&symlinked),
            None,
            "a symlink is not followed"
        );

        let hard = dir.path().join("hard.lock");
        std::fs::hard_link(&record, &hard).expect("hard link");
        assert_eq!(
            read_holder_at(&hard),
            None,
            "a multiply-linked inode is refused"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn read_holder_at_reads_a_fifo_as_none_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        mkfifo(&path);

        assert_eq!(within_5s(move || read_holder_at(&path)), None);
    }

    #[test]
    fn read_holder_at_refuses_a_record_over_the_cap_and_reads_one_at_it() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let path = run_lock_path(dir.path());
        let holder = LockHolder {
            run_id: "r1".to_owned(),
            pgid: 4242,
            started_at: "2026-10-28T00:00:00Z".to_owned(),
        };
        let cap = usize::try_from(HOLDER_READ_MAX_BYTES).expect("cap fits usize");
        let padded = |len: usize| {
            let mut bytes = serde_json::to_vec_pretty(&holder).expect("serialize");
            assert!(bytes.len() < len);
            bytes.resize(len, b' ');
            bytes
        };

        std::fs::write(&path, padded(cap)).expect("a record of exactly the cap");
        assert_eq!(read_holder_at(&path), Some(holder.clone()));

        std::fs::write(&path, padded(cap + 1)).expect("a record one byte over");
        assert_eq!(read_holder_at(&path), None, "over the cap is not a record");
    }
}
