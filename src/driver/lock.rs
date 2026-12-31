//! The launcher's run lock: `flock(2)`, so the kernel releases it even on `SIGKILL`, unlike a PID
//! file. A forked child holds a copy of the descriptor until its exec, so a release can lag.
//! A loser never truncates, and an unreadable record means held by an unknown run, never free.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::fs::{flock, FlockOperation};
use serde::{Deserialize, Serialize};

use crate::error::LockError;

/// Guards one launcher per run directory.
pub const RUN_LOCK_FILE: &str = "launcher.lock";

/// The worst measured probe-induced refusal window was 63 ms; a real holder is still reported
/// within half a second.
pub const ACQUIRE_RETRY_BUDGET: Duration = Duration::from_millis(500);

pub fn run_lock_path(run_dir: &Path) -> PathBuf {
    run_dir.join(RUN_LOCK_FILE)
}

/// Advisory only: `flock` enforces, this says which run holds it. Tampering changes a message and
/// never grants a second lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockHolder {
    pub run_id: String,
    /// Equal to the driver's pid, because `setpgid(0, 0)` ran at run entry.
    pub pgid: u32,
    /// When the lock was acquired, RFC3339 to second precision.
    pub started_at: String,
}

/// Keep it in the launcher's run state: dropping it releases the lock. Deliberately no `impl Drop`:
/// closing the file is the one release path.
pub struct RunLock {
    /// Its job is to stay open; only [`RunLock::is_at`] reads it. Not named `_file`, which would
    /// invite deleting it.
    file: File,
    /// The record this run wrote into the lock file after winning.
    holder: LockHolder,
}

impl RunLock {
    /// What this lock's own file says about it.
    pub fn holder(&self) -> &LockHolder {
        &self.holder
    }

    /// Compares device and inode. A holder that unlinks its lock file asks first, so it never
    /// removes somebody else's.
    pub fn is_at(&self, path: &Path) -> bool {
        let (Ok(held), Ok(named)) = (self.file.metadata(), std::fs::symlink_metadata(path)) else {
            return false;
        };
        held.dev() == named.dev() && held.ino() == named.ino()
    }
}

/// A record is under 200 bytes; anything larger reads as no holder.
const HOLDER_READ_MAX_BYTES: u64 = 4096;

/// The one open of every lock file: no symlink, no blocking on a FIFO, and only a regular file with
/// exactly one link, so nothing planted is truncated or read as this run's lock.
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

/// Creates a missing lock file without truncating. Read+write on purpose: a write-only nonblocking
/// open of a reader-less FIFO fails with ENXIO before the type check.
pub fn ensure_lock_file(path: &Path) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    open_lock_file(path, &mut options).map(drop)
}

/// One non-blocking attempt. Never truncate on open, which would destroy the holder's record; write
/// it only after winning. The caller makes sure the directory exists.
pub fn acquire_at(path: &Path, run_id: &str, pgid: u32) -> Result<RunLock, LockError> {
    // `.truncate(false)` is explicit: never truncate on open, and clippy's
    // `suspicious_open_options` wants the choice.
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
        // Somebody else has it; `EAGAIN` is the same value on every targeted platform.
        Err(errno) if errno == rustix::io::Errno::WOULDBLOCK => {
            return Err(match read_holder_at(path) {
                Some(holder) => LockError::HeldBy {
                    run_id: holder.run_id,
                    pgid: holder.pgid,
                    started_at: holder.started_at,
                },
                // Held, with an unreadable record. Never "not held".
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

    // Truncating through the held descriptor drops only a predecessor's bytes. Never a temp file
    // plus `persist`: a rename replaces the inode and leaves the path unlocked.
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

    // 0644: a loser may be another uid (container mount, shared CI runner) and must be able to read
    // it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o644))?;
    }

    Ok(())
}

/// Never writes or truncates. A link or FIFO reads as `None`, since the record names the pgid
/// `driver stop` signals. `None` means holder unknown, never not held.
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

/// A probe's shared hold is momentary, so retry refusals with doubling sleeps (1 to 50 ms) until
/// `budget`. `Unavailable` returns at once; there is always one attempt.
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

/// `Unknown` is never a synonym for `Free`: that turns an I/O fault into a claim that nothing runs.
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

/// Never creates the file. A link, FIFO or directory is `Unknown(EINVAL)`. A child forked during
/// the probe keeps the shared lock until its exec; acquirers retry through that.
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

/// How long tests wait out a sibling test thread's forked child. A hang bound, not a timing
/// expectation.
#[cfg(test)]
pub(crate) const FORK_WINDOW_BUDGET: Duration = Duration::from_secs(30);

/// Test-only [`probe_at`] that polls while `Held`: a sibling test's forked child holds a dropped
/// guard's descriptor until its exec.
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

        // The lock is held before the record is written; `None` becomes `HeldByUnknownRun`, never
        // "not held".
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

        // A sibling test's forked child can still hold the Free probe's shared lock; acquirers
        // retry through that.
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

    /// A symlink at the lock path is never followed.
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

    /// `O_CREAT` must not create a dangling symlink's target.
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

    /// A hard link is a regular file, so only the link count stops `set_len(0)` truncating the
    /// user's file.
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

    /// A missing file is created, an existing one never truncated.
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

    /// No link is followed or written through.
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

    /// A FIFO is refused as not a regular file, without blocking.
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

    /// A FIFO is refused as not a regular file, without blocking.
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

    /// A symlink to a lock held elsewhere must not make this run's lock read as `Held`.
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
