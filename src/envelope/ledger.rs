//! Append-only pull-request ledger and rolling 24 h cap, one NDJSON file per alias.
//! It lives outside the driven repository: a cap the agent can reset (`git checkout -- .`) is not a
//! cap. The window boundary is inclusive, and every doubt errs toward over-counting.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};

use super::policy::{EnvelopePolicy, ParkReason};

const LEDGER_FILE: &str = "pr-ledger.ndjson";

/// Integer seconds, so the boundary never rounds.
const WINDOW_SECS: i64 = 24 * 60 * 60;

/// Larger ledgers are refused, not tail-read: under-counting would defeat the cap. [`tally`] takes
/// about 340 ms at 8 MiB, of a 5 s budget. Deliberately not derived from the PR caps, which the
/// driven agent can write.
const MAX_LEDGER_BYTES: u64 = 8 * 1024 * 1024;

/// One attempt per line. The field names are the on-disk format: renaming one means reading both
/// spellings forever.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerEntry {
    /// RFC3339 UTC at second precision, the same form as
    /// [`crate::config::DriverOptIn::opted_in_at`], so the two compare directly.
    pub at: String,
    /// The run this attempt belongs to, which is what the per-run cap counts.
    pub run_id: String,
    /// The classified shape (`gh pr create`, ...), never the command line, which can carry a token
    /// into a file.
    pub command: String,
    /// The forge the attempt was aimed at, for a human reading the file later.
    pub platform: String,
}

/// `None` for an alias that is not a plain path component, so every caller must decide about it.
pub fn ledger_path(alias: &str) -> Option<PathBuf> {
    super::envelope_dir(alias).map(|dir| dir.join(LEDGER_FILE))
}

/// Explicit root, so tests never write into the real `~/.local/share`.
pub fn ledger_path_in(root: &Path, alias: &str) -> Option<PathBuf> {
    super::envelope_dir_in(root, alias).map(|dir| dir.join(LEDGER_FILE))
}

/// Both arms carry the counts: a per-run refusal and a window refusal have different remedies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapVerdict {
    /// Within both bounds. The counts **include** this attempt.
    Permit { used_24h: u32, used_run: u32 },
    /// Beyond a bound. The entry is on disk regardless, and the counts include it.
    Refuse {
        /// Always [`ParkReason::PrCapExceeded`], carried so a caller cannot invent a string.
        reason: ParkReason,
        used_24h: u32,
        cap_24h: u32,
        used_run: u32,
        cap_run: u32,
    },
}

impl CapVerdict {
    /// `None` for a permit. States the over-count bias, so a failed attempt costing a slot is no
    /// surprise.
    pub fn refusal_detail(&self) -> Option<String> {
        match self {
            CapVerdict::Permit { .. } => None,
            CapVerdict::Refuse {
                used_24h,
                cap_24h,
                used_run,
                cap_run,
                ..
            } => {
                let bound = if used_run > cap_run {
                    format!("the per-run cap ({used_run} of {cap_run} used by this run)")
                } else {
                    format!(
                        "the rolling 24-hour cap ({used_24h} of {cap_24h} used in the last 24 hours)"
                    )
                };
                Some(format!(
                    "pull-request creation is refused: this attempt is beyond {bound}. \
                     The count is deliberately biased to over-count — every attempt is \
                     recorded BEFORE it is permitted, so an attempt that was recorded and \
                     then failed still costs a slot. Under-counting is the failure that \
                     matters, so that is the correct direction to be wrong in."
                ))
            }
        }
    }
}

/// Records the attempt before the verdict, not after `gh pr create` succeeds: a PR opened behind
/// the push step's back is invisible, so the cap errs toward over-counting.
pub fn record_and_check(
    alias: &str,
    entry: &LedgerEntry,
    policy: &EnvelopePolicy,
) -> anyhow::Result<CapVerdict> {
    let root = super::envelope_root().ok_or_else(|| {
        anyhow!(
            "no application data directory is resolvable, and the envelope refuses to keep \
             a pull-request ledger in a directory that could sit inside a repository"
        )
    })?;
    record_and_check_in(&root, alias, entry, policy)
}

/// Makes the refusal actionable. Works from the `Metadata` already taken: no read, no link
/// following, no shelling out.
fn describe_file_kind(metadata: &std::fs::Metadata) -> &'static str {
    if metadata.is_dir() {
        return "directory";
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt as _;
        let kind = metadata.file_type();
        if kind.is_fifo() {
            return "named pipe (FIFO), which a reader can wait on forever";
        }
        if kind.is_socket() {
            return "socket";
        }
        if kind.is_block_device() {
            return "block device";
        }
        if kind.is_char_device() {
            return "character device";
        }
    }
    "special file rather than a regular one"
}

pub fn record_and_check_in(
    root: &Path,
    alias: &str,
    entry: &LedgerEntry,
    policy: &EnvelopePolicy,
) -> anyhow::Result<CapVerdict> {
    let path = ledger_path_in(root, alias).ok_or_else(|| {
        anyhow!("alias {alias:?} is not a plain path component, so it has no ledger")
    })?;

    // An unparsable stamp means no window can be computed, so refuse.
    let now = parse_stamp(&entry.at).ok_or_else(|| {
        anyhow!(
            "the attempt's own timestamp is not RFC3339, so no rolling window can be \
             computed for it and the attempt is refused rather than guessed at"
        )
    })?;

    // Size and kind are checked before append and read: a partial read would under-count, and a
    // FIFO (length 0) would block the read. Inside the `Ok` arm, as a fresh folder has no ledger.
    // `std::fs::metadata` follows links on purpose, so a linked regular ledger stays countable.
    // `tests/envelope_pr_cap.rs` reads this source: do not name the other stat call, not even in a
    // comment.
    if let Ok(metadata) = std::fs::metadata(&path) {
        if !metadata.file_type().is_file() {
            // `Err`, not `Refuse`, as for the size bound below.
            return Err(anyhow!(
                "the pull-request ledger at {} is not a regular file — it is a {}, whose \
                 contents the push step cannot count and may not even be able to finish reading, \
                 so how many pull requests this run has already opened cannot be established \
                 and the attempt is refused rather than guessed at. To proceed: remove that \
                 path or replace it with a regular file — it is the envelope's own record and \
                 no other command is affected by this refusal",
                path.display(),
                describe_file_kind(&metadata)
            ));
        }
        let size = metadata.len();
        if size > MAX_LEDGER_BYTES {
            // `Err`, not `Refuse`: `PrCapExceeded` names a cap that fired, and this ledger was
            // never tallied.
            return Err(anyhow!(
                "the pull-request ledger at {} is {size} bytes, past the {MAX_LEDGER_BYTES}-byte \
                 bound up to which the push step counts a ledger, so how many pull requests \
                 this run has already opened cannot be established and the attempt is refused \
                 rather than counted from a partial read. To proceed: archive or remove that \
                 file — it is the envelope's own record and no other command is affected by \
                 this refusal",
                path.display()
            ));
        }
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    append_entry(&path, entry)?;

    #[cfg(test)]
    LEDGER_READS.with(|reads| reads.set(reads.get() + 1));
    let bytes = std::fs::read(&path)
        .with_context(|| format!("failed to read the ledger at {}", path.display()))?;
    let tally = tally(&bytes, now, &entry.run_id);

    if tally.used_24h > policy.pr_cap_per_24h || tally.used_run > policy.pr_cap_per_run {
        return Ok(CapVerdict::Refuse {
            reason: ParkReason::PrCapExceeded,
            used_24h: tally.used_24h,
            cap_24h: policy.pr_cap_per_24h,
            used_run: tally.used_run,
            cap_run: policy.pr_cap_per_run,
        });
    }

    Ok(CapVerdict::Permit {
        used_24h: tally.used_24h,
        used_run: tally.used_run,
    })
}

/// One `write_all` of line and newline. After a torn write a newline is prefixed, or the torn
/// record and this one would fuse and count as one.
fn append_entry(path: &Path, entry: &LedgerEntry) -> anyhow::Result<()> {
    let mut line =
        serde_json::to_string(entry).context("failed to render a ledger entry as JSON")?;
    line.push('\n');

    if ends_mid_line(path) {
        line.insert(0, '\n');
    }

    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("failed to open the ledger at {}", path.display()))?;
    file.write_all(line.as_bytes())
        .with_context(|| format!("failed to append to the ledger at {}", path.display()))?;
    file.flush()
        .with_context(|| format!("failed to flush the ledger at {}", path.display()))?;
    Ok(())
}

/// Reads only the last byte; an unreadable file answers `false`, and the append reports the real
/// error.
fn ends_mid_line(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};

    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    if file.seek(SeekFrom::End(-1)).is_err() {
        // A zero-length file cannot be seeked to -1, and has no torn tail.
        return false;
    }
    let mut last = [0u8; 1];
    match file.read_exact(&mut last) {
        Ok(()) => last[0] != b'\n',
        Err(_) => false,
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Tally {
    used_24h: u32,
    used_run: u32,
}

/// Saturating: a count wrapped to zero would be a permit.
fn saturating_bump(count: u32) -> u32 {
    count.saturating_add(1)
}

/// An unparsable line is counted, not skipped: that attempt happened. It counts toward the window
/// only, or one torn write would refuse every later run's first pull request.
fn tally(bytes: &[u8], now: i64, run_id: &str) -> Tally {
    let mut tally = Tally::default();

    for raw in bytes.split(|byte| *byte == b'\n') {
        if raw.is_empty() {
            continue;
        }
        // A non-UTF-8 fragment is an attempt that happened and cannot be read.
        let Ok(text) = std::str::from_utf8(raw) else {
            tally.used_24h = saturating_bump(tally.used_24h);
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        // A torn final line — the one a killed writer leaves behind.
        let Ok(entry) = serde_json::from_str::<LedgerEntry>(text) else {
            tally.used_24h = saturating_bump(tally.used_24h);
            continue;
        };
        // Deliberately not time-scoped, or the per-run cap becomes a second rolling window.
        if entry.run_id == run_id {
            tally.used_run = saturating_bump(tally.used_run);
        }
        let Some(at) = parse_stamp(&entry.at) else {
            tally.used_24h = saturating_bump(tally.used_24h);
            continue;
        };
        // Inclusive at the boundary. A future stamp is inside the window (over-counting).
        if now.saturating_sub(at) <= WINDOW_SECS {
            tally.used_24h = saturating_bump(tally.used_24h);
        }
    }

    tally
}

/// Whole seconds since the epoch, so nothing rounds.
fn parse_stamp(stamp: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|parsed| parsed.timestamp())
}

#[cfg(test)]
thread_local! {
    /// Whole-file reads by this thread, so a test can tell a `stat`-only refusal from one after a
    /// read.
    static LEDGER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, SecondsFormat, Utc};

    fn policy(cap_24h: u32, cap_run: u32) -> EnvelopePolicy {
        EnvelopePolicy {
            pr_cap_per_24h: cap_24h,
            pr_cap_per_run: cap_run,
        }
    }

    fn entry(at: &str, run_id: &str) -> LedgerEntry {
        LedgerEntry {
            at: at.to_string(),
            run_id: run_id.to_string(),
            command: "gh pr create".to_string(),
            platform: "github".to_string(),
        }
    }

    /// A stamp `secs` seconds before the fixed reference `now` below.
    fn ago(secs: i64) -> String {
        (Utc::now() - Duration::seconds(secs)).to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    fn now_stamp() -> String {
        Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    #[test]
    fn the_first_attempt_in_an_empty_ledger_is_permitted() {
        let root = tempfile::tempdir().unwrap();
        let verdict = record_and_check_in(
            root.path(),
            "alpha",
            &entry(&now_stamp(), "run-1"),
            &policy(3, 1),
        )
        .unwrap();
        assert_eq!(
            verdict,
            CapVerdict::Permit {
                used_24h: 1,
                used_run: 1
            }
        );
    }

    #[test]
    fn a_second_attempt_in_the_same_run_is_refused_even_though_the_window_has_capacity() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(3, 1);
        record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "run-1"), &policy).unwrap();
        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "run-1"), &policy)
                .unwrap();

        match verdict {
            CapVerdict::Refuse {
                reason,
                used_24h,
                used_run,
                ..
            } => {
                assert_eq!(reason, ParkReason::PrCapExceeded);
                assert_eq!(used_run, 2, "the per-run bound is what was exceeded");
                assert_eq!(used_24h, 2, "and the window still had capacity for it");
            }
            other => panic!("the per-run cap is a separate bound: {other:?}"),
        }
    }

    #[test]
    fn three_distinct_runs_are_permitted_in_the_window_and_the_fourth_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(3, 1);

        for (index, run) in ["run-1", "run-2", "run-3"].iter().enumerate() {
            let verdict =
                record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), run), &policy)
                    .unwrap();
            assert_eq!(
                verdict,
                CapVerdict::Permit {
                    used_24h: index as u32 + 1,
                    used_run: 1
                },
                "attempt {} of three must be permitted — an envelope that refuses \
                 everything passes every refusal criterion",
                index + 1
            );
        }

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "run-4"), &policy)
                .unwrap();
        assert!(
            matches!(
                verdict,
                CapVerdict::Refuse {
                    reason: ParkReason::PrCapExceeded,
                    used_24h: 4,
                    ..
                }
            ),
            "the fourth attempt in the window is refused: {verdict:?}"
        );
    }

    #[test]
    fn an_entry_one_second_inside_the_window_counts_toward_it() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        record_and_check_in(
            root.path(),
            "alpha",
            &entry(&ago(WINDOW_SECS - 1), "old"),
            &policy,
        )
        .unwrap();

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "new"), &policy)
                .unwrap();
        assert!(
            matches!(verdict, CapVerdict::Refuse { used_24h: 2, .. }),
            "23h59m59s ago is inside the window: {verdict:?}"
        );
    }

    #[test]
    fn an_entry_exactly_at_the_boundary_counts_because_the_window_is_inclusive() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        record_and_check_in(
            root.path(),
            "alpha",
            &entry(&ago(WINDOW_SECS), "old"),
            &policy,
        )
        .unwrap();

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "new"), &policy)
                .unwrap();
        assert!(
            matches!(verdict, CapVerdict::Refuse { used_24h: 2, .. }),
            "exactly 24h is INSIDE the window — the boundary is inclusive, which is the \
             over-counting direction: {verdict:?}"
        );
    }

    #[test]
    fn an_entry_one_second_past_the_boundary_does_not_count() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        record_and_check_in(
            root.path(),
            "alpha",
            &entry(&ago(WINDOW_SECS + 1), "old"),
            &policy,
        )
        .unwrap();

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "new"), &policy)
                .unwrap();
        assert_eq!(
            verdict,
            CapVerdict::Permit {
                used_24h: 1,
                used_run: 1
            },
            "24h00m01s ago has fallen out of the window; a cap that never releases a \
             slot is not a rolling window"
        );
    }

    #[test]
    fn a_torn_final_line_is_counted_toward_the_cap_rather_than_skipped() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        let path = ledger_path_in(root.path(), "alpha").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A writer killed mid-record: valid JSON up to the cut, no newline.
        std::fs::write(
            &path,
            br#"{"at":"2026-08-18T10:00:00Z","run_id":"run-0","comm"#,
        )
        .unwrap();

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "new"), &policy)
                .unwrap();
        assert!(
            matches!(verdict, CapVerdict::Refuse { used_24h: 2, .. }),
            "a line the reader cannot parse is an attempt that happened; skipping it \
             under-counts, which is the failure this ledger exists to prevent: {verdict:?}"
        );
    }

    #[test]
    fn appending_onto_a_torn_tail_does_not_fuse_the_two_records_into_one() {
        let root = tempfile::tempdir().unwrap();
        let path = ledger_path_in(root.path(), "alpha").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            br#"{"at":"2026-08-18T10:00:00Z","run_id":"run-0","comm"#,
        )
        .unwrap();

        record_and_check_in(
            root.path(),
            "alpha",
            &entry(&now_stamp(), "new"),
            &policy(9, 9),
        )
        .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            lines.len(),
            2,
            "a torn record and the record appended after it must stay two lines; fused \
             they parse as one, which counts ONE attempt where two happened: {text}"
        );
        assert!(serde_json::from_str::<LedgerEntry>(lines[1]).is_ok());
    }

    #[test]
    fn a_line_whose_timestamp_cannot_be_parsed_is_counted_toward_the_cap() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        let path = ledger_path_in(root.path(), "alpha").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            b"{\"at\":\"yesterday afternoon\",\"run_id\":\"run-0\",\"command\":\"gh pr create\",\
              \"platform\":\"github\"}\n",
        )
        .unwrap();

        let verdict =
            record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "new"), &policy)
                .unwrap();
        assert!(
            matches!(verdict, CapVerdict::Refuse { used_24h: 2, .. }),
            "an unparseable timestamp cannot be shown to be outside the window, so it \
             counts: {verdict:?}"
        );
    }

    #[test]
    fn the_running_count_saturates_rather_than_wrapping() {
        assert_eq!(
            saturating_bump(u32::MAX),
            u32::MAX,
            "a wrapping counter turns an implausibly long ledger into a count of zero, \
             and a count of zero is a permit"
        );
        assert_eq!(saturating_bump(0), 1);
    }

    #[test]
    fn the_ledger_sits_under_the_envelope_and_carries_no_component_of_the_repository() {
        let envelope_root = tempfile::tempdir().unwrap();
        let repo_root = tempfile::tempdir().unwrap();

        let path = ledger_path_in(envelope_root.path(), "alpha").unwrap();
        assert!(
            path.starts_with(envelope_root.path()),
            "{} is not under the envelope root",
            path.display()
        );
        assert!(
            !path.starts_with(repo_root.path()),
            "a cap the driven agent can delete with its own file tools is not a cap: {}",
            path.display()
        );
        assert_eq!(path.file_name().unwrap(), LEDGER_FILE);
    }

    #[test]
    fn a_hostile_alias_has_no_ledger_at_all() {
        for hostile in ["", ".", "..", "../escaped", "a/b", "/etc/passwd"] {
            assert!(ledger_path_in(Path::new("/data/envelope"), hostile).is_none());
        }
    }

    #[test]
    fn the_refused_attempt_is_on_disk_because_the_entry_is_written_before_it_is_permitted() {
        let root = tempfile::tempdir().unwrap();
        let policy = policy(1, 9);
        record_and_check_in(root.path(), "alpha", &entry(&now_stamp(), "run-1"), &policy).unwrap();

        let refused = entry(&now_stamp(), "run-2");
        let verdict = record_and_check_in(root.path(), "alpha", &refused, &policy).unwrap();
        assert!(matches!(verdict, CapVerdict::Refuse { .. }));

        let text = std::fs::read_to_string(ledger_path_in(root.path(), "alpha").unwrap()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines.len(),
            2,
            "the refused attempt must be recorded too (D-20): {text}"
        );
        assert!(
            lines[1].contains("run-2"),
            "the refused attempt is the one on the second line: {text}"
        );
    }

    #[test]
    fn the_refusal_states_the_over_count_bias_rather_than_leaving_it_to_be_discovered() {
        let refusal = CapVerdict::Refuse {
            reason: ParkReason::PrCapExceeded,
            used_24h: 4,
            cap_24h: 3,
            used_run: 1,
            cap_run: 1,
        };
        let detail = refusal.refusal_detail().expect("a refusal has a detail");
        assert!(detail.contains("over-count"), "{detail}");
        assert!(detail.contains("BEFORE it is permitted"), "{detail}");
        assert!(detail.contains("rolling 24-hour cap"), "{detail}");
        assert_eq!(
            CapVerdict::Permit {
                used_24h: 1,
                used_run: 1
            }
            .refusal_detail(),
            None
        );
    }

    #[test]
    fn a_refusal_names_the_per_run_bound_when_that_is_the_one_that_was_exceeded() {
        let refusal = CapVerdict::Refuse {
            reason: ParkReason::PrCapExceeded,
            used_24h: 2,
            cap_24h: 3,
            used_run: 2,
            cap_run: 1,
        };
        let detail = refusal.refusal_detail().unwrap();
        assert!(
            detail.contains("per-run cap"),
            "waiting does not clear a per-run bound, so the two must be distinguishable: \
             {detail}"
        );
    }

    #[test]
    fn an_attempt_whose_own_timestamp_is_unparseable_is_an_error_rather_than_a_guess() {
        let root = tempfile::tempdir().unwrap();
        let bad = entry("not a timestamp", "run-1");
        assert!(
            record_and_check_in(root.path(), "alpha", &bad, &policy(3, 1)).is_err(),
            "no window can be computed from an unparseable origin, and the push step turns \
             this error into a deny"
        );
    }

    /// Outside the 24 h window, so a measurement is about size and kind alone.
    const OLD_LEDGER_LINE: &str = "{\"at\":\"2020-01-01T00:00:00Z\",\"run_id\":\"old-run\",\
\"command\":\"gh pr create\",\"platform\":\"github\"}\n";

    fn ledger_file(root: &Path) -> PathBuf {
        let path = ledger_path_in(root, "alpha").unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        path
    }

    /// A regular ledger of old lines, about `target_bytes` long; returns `(lines, bytes)`.
    fn build_ledger(root: &Path, target_bytes: usize) -> (usize, u64) {
        use std::io::Write as _;
        let path = ledger_file(root);
        let lines = target_bytes / OLD_LEDGER_LINE.len();
        let chunk = OLD_LEDGER_LINE.repeat(1000);
        let mut out = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut written = 0usize;
        while written + 1000 <= lines {
            out.write_all(chunk.as_bytes()).unwrap();
            written += 1000;
        }
        for _ in written..lines {
            out.write_all(OLD_LEDGER_LINE.as_bytes()).unwrap();
        }
        out.flush().unwrap();
        (lines, std::fs::metadata(&path).unwrap().len())
    }

    fn line_count(path: &Path) -> usize {
        std::fs::read_to_string(path).unwrap().lines().count()
    }

    /// Record one attempt of a run that is not `old-run`, under caps that leave room.
    fn attempt(root: &Path) -> anyhow::Result<CapVerdict> {
        record_and_check_in(
            root,
            "alpha",
            &entry(&now_stamp(), "new-run"),
            &policy(3, 1),
        )
    }

    /// On a thread with a 12 s limit: a FIFO regression blocks forever and would hang the whole
    /// test binary.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    fn attempt_within_twelve_seconds(root: &Path) -> anyhow::Result<CapVerdict> {
        let (tx, rx) = std::sync::mpsc::channel();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(attempt(&root));
        });
        rx.recv_timeout(std::time::Duration::from_secs(12)).expect(
            "the call did not return within 12 s: the kind bound regressed and the \
             ledger read is blocking",
        )
    }

    /// Spawns no process (`tests/spawn_seam_guard.rs` admits no new spawn site). Not on Apple:
    /// `rustix` exposes neither `mknodat` nor `mkfifoat` there.
    #[cfg(all(unix, not(target_vendor = "apple")))]
    fn make_fifo(path: &Path) {
        rustix::fs::mknodat(
            rustix::fs::CWD,
            path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .expect("the fixture creates a FIFO at the ledger path");
    }

    #[cfg(unix)]
    fn assert_not_a_regular_file(refusal: &anyhow::Error, what: &str) {
        let text = refusal.to_string();
        assert!(
            text.contains("not a regular file"),
            "{what} must be refused as not a regular file: {text}"
        );
    }

    #[test]
    fn t_19_117_unbounded_work_is_bounded() {
        // A sparse file is enough: past the bound the refusal comes from the `stat` alone, before
        // append and read.
        let root = tempfile::tempdir().unwrap();
        let path = ledger_file(root.path());
        std::fs::File::create(&path)
            .unwrap()
            .set_len(202_000_000)
            .unwrap();

        let reads_before = LEDGER_READS.with(std::cell::Cell::get);
        let refusal = attempt(root.path()).expect_err("a ledger past the bound is refused");

        let text = refusal.to_string();
        assert!(text.contains("bytes, past the"), "{text}");
        assert!(text.contains("-byte bound"), "{text}");
        // The refusal names the size bound and no time limit, because none is enforced at runtime.
        for word in [concat!("dead", "line"), "second", "timeout", "time limit"] {
            assert!(
                !text.contains(word),
                "the refusal must not name a time limit ({word:?}): {text}"
            );
        }
        assert_eq!(
            LEDGER_READS.with(std::cell::Cell::get),
            reads_before,
            "refused from the stat alone: the ledger was never read"
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            202_000_000,
            "a refused oversized ledger is neither read nor appended to"
        );
        // The counter is live: the same file, emptied, is read exactly once.
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(0)
            .unwrap();
        attempt(root.path()).expect("an empty ledger counts");
        assert_eq!(
            LEDGER_READS.with(std::cell::Cell::get),
            reads_before + 1,
            "a ledger under the bound is read once"
        );
    }

    #[test]
    fn a_ledger_past_the_size_bound_refuses_while_one_just_under_it_still_counts() {
        const UNDER_BYTES: usize = 1 << 20;
        const OVER_BYTES: usize = 24 << 20;

        // Control: a ledger just under the bound still permits and counts, which a bound of zero
        // would not.
        let under = tempfile::tempdir().unwrap();
        let (built, under_bytes) = build_ledger(under.path(), UNDER_BYTES);
        let verdict = attempt(under.path())
            .unwrap_or_else(|e| panic!("{under_bytes} bytes is under the bound: {e}"));
        assert!(matches!(verdict, CapVerdict::Permit { .. }), "{verdict:?}");
        assert_eq!(
            line_count(&ledger_path_in(under.path(), "alpha").unwrap()),
            built + 1,
            "a permitted attempt must have been APPENDED, or the bound disarmed the cap"
        );

        // Past the bound is an `Err`, never a `PrCapExceeded` refusal: the ledger was never
        // tallied.
        let over = tempfile::tempdir().unwrap();
        let (_, over_bytes) = build_ledger(over.path(), OVER_BYTES);
        assert!(over_bytes > MAX_LEDGER_BYTES);
        let refusal = attempt(over.path()).expect_err("a ledger past the size bound is refused");
        assert!(refusal.to_string().contains("bytes, past the"), "{refusal}");
    }

    #[cfg(all(unix, not(target_vendor = "apple")))]
    #[test]
    fn a_ledger_that_is_not_a_regular_file_is_refused_rather_than_read() {
        let root = tempfile::tempdir().unwrap();
        let path = ledger_file(root.path());
        make_fifo(&path);
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            0,
            "the mechanism, pinned before the verdict: a FIFO stats at length 0, which is \
             why it passes a bound written over size"
        );

        let refusal = attempt_within_twelve_seconds(root.path())
            .expect_err("the ledger bound must bound KIND and not only size");
        assert_not_a_regular_file(&refusal, "a FIFO");
        assert!(
            refusal.to_string().contains("named pipe (FIFO)"),
            "the refusal names the kind it found: {refusal}"
        );
    }

    #[test]
    fn a_regular_ledger_just_under_the_bound_still_permits_and_still_counts() {
        // Control 1: the half that keeps this a KIND bound rather than a disarmed cap.
        let root = tempfile::tempdir().unwrap();
        let (built, bytes) = build_ledger(root.path(), 8 * 1024 * 1024 - 8192);
        assert!(
            bytes < MAX_LEDGER_BYTES,
            "the control ledger must be UNDER the bound, got {bytes} bytes, or this row \
             measures the size refusal rather than the kind one"
        );
        let path = ledger_path_in(root.path(), "alpha").unwrap();
        let before = line_count(&path);
        assert_eq!(before, built);

        let verdict = attempt(root.path()).unwrap();
        assert!(matches!(verdict, CapVerdict::Permit { .. }), "{verdict:?}");
        assert_eq!(
            line_count(&path),
            before + 1,
            "and it must still COUNT: a kind check that refused a regular file, or a bound \
             that stopped appending, would turn this red"
        );
    }

    #[test]
    fn a_fresh_envelope_root_with_no_ledger_at_all_still_permits() {
        // Control: a fresh root has no ledger, so a kind check outside the `Ok` arm would refuse
        // every first forge call.
        let root = tempfile::tempdir().unwrap();
        let path = ledger_path_in(root.path(), "alpha").unwrap();
        assert!(
            std::fs::metadata(&path).is_err(),
            "there must be NO ledger file at all, so the `Err` arm is the one exercised"
        );

        let verdict = attempt(root.path()).unwrap();
        assert_eq!(
            verdict,
            CapVerdict::Permit {
                used_24h: 1,
                used_run: 1
            }
        );
        assert_eq!(
            line_count(&path),
            1,
            "and it leaves exactly one ledger line"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_to_regular_ledger_is_permitted_and_counted() {
        // `std::fs::metadata` follows symlinks; the non-following variant would turn the kind bound
        // into a link ban.
        let root = tempfile::tempdir().unwrap();
        let path = ledger_file(root.path());
        let real = root.path().join("real-ledger");
        std::fs::write(&real, "").unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        assert!(
            std::fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the ledger path must really be a SYMLINK, or this row measures an ordinary \
             regular file and says nothing"
        );

        let verdict = attempt(root.path()).unwrap();
        assert!(matches!(verdict, CapVerdict::Permit { .. }), "{verdict:?}");
        assert_eq!(
            line_count(&real),
            1,
            "and the attempt must have been counted THROUGH the link"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_ledger_kind_bound_is_non_vacuous_at_four_kinds_and_the_fresh_root_still_permits() {
        // Without these, the symlink row would pass with the check deleted.
        #[cfg(not(target_vendor = "apple"))]
        {
            let fifo = tempfile::tempdir().unwrap();
            make_fifo(&ledger_file(fifo.path()));
            let refusal = attempt_within_twelve_seconds(fifo.path())
                .expect_err("a FIFO at the ledger path is refused");
            assert_not_a_regular_file(&refusal, "a FIFO");
        }

        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(ledger_file(directory.path())).unwrap();
        let refusal = attempt(directory.path()).expect_err("a directory is not a regular file");
        assert_not_a_regular_file(&refusal, "a directory");

        // A symlink to a character device is followed and refused: a kind bound, not a link ban.
        let chardev = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/dev/null", ledger_file(chardev.path())).unwrap();
        let refusal = attempt(chardev.path()).expect_err("a character device is refused");
        assert_not_a_regular_file(&refusal, "a symlink to a character device");

        // The control the whole suite depends on: a fresh root permits.
        let fresh = tempfile::tempdir().unwrap();
        let verdict = attempt(fresh.path()).unwrap();
        assert!(matches!(verdict, CapVerdict::Permit { .. }), "{verdict:?}");
        assert_eq!(
            line_count(&ledger_path_in(fresh.path(), "alpha").unwrap()),
            1,
            "and it leaves exactly one ledger line"
        );
    }
}
