//! Byte-offset tail (OBS-01, OBS-06, D-13).
//!
//! **Phase 31 trimmed this file to the tail.** The tolerant NDJSON record parse
//! (`JournalRecord`, `parse_line`, `read_all`, the `seq` gap check) read the
//! legacy `drive` run journal, which is deleted. What stays is the byte-offset
//! tail the Driver tab uses to follow a launcher run's `LOG.md`.
//!
//! The tail is **tolerant by construction and never fatal**: every line arriving
//! here comes from a file an untrusted agent's output shaped. A non-UTF-8
//! fragment is skipped, a torn trailing line is left for the next read, and no
//! panicking accessor exists in the non-test region of this file. Serde's strict
//! unknown-field rejection attribute is never opted into anywhere under `src/`
//! (`tests/spawn_seam_guard.rs::no_executable_line_in_src_opts_into_strict_unknown_field_rejection`).
//!
//! ## Why the tail splits on bytes
//!
//! The standard line-iterating reader wrapper (`BufReader::lines()`) treats
//! end-of-file as a line terminator, so it yields a **torn** trailing line as if
//! it were complete. That turns a self-healing torn write into a permanently
//! lost event — the exact failure D-13 forbids. Measured against a file whose
//! last line was torn:
//!
//! ```text
//! BufReader::lines  -> ["{\"a\":1}", "{\"b\":2}", "{\"c\":tor"]   <-- yields the TORN line
//! tail_file         -> ["{\"a\":1}", "{\"b\":2}"]                 <-- leaves it for next read
//! ```
//!
//! So the tail reads bytes, stops at the last `\n`, and leaves any trailing
//! partial line unconsumed to be re-read once the writer finishes it.
//!
//! ## What the tail notices about the file, and what the caller must
//!
//! [`tail_file`] detects **truncation only**: a file shorter than the cursor. It
//! works on a handle and cannot tell that the path now names another file. The
//! caller owns that check, as `read_log_delta` does by comparing `(dev, ino)`:
//! without it, a longer file put in place of the log would be read from the middle.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use super::MAX_TAIL_BYTES;

/// How far into a log a reader has already consumed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TailCursor {
    /// Byte offset of the first unconsumed byte.
    pub offset: u64,
}

/// The result of one tail read.
#[derive(Debug, Default)]
pub struct TailRead {
    /// Complete, newline-terminated lines only.
    pub lines: Vec<String>,
    /// Advance the caller's stored cursor to this.
    pub cursor: TailCursor,
    /// The file is shorter than the cursor, so it was read from the start: whatever
    /// the caller gathered before is stale, and it starts its ring over.
    pub restarted: bool,
    /// A line exceeded [`MAX_TAIL_BYTES`] and was stepped over. Diagnostic.
    ///
    /// This branch is **pure defence against a corrupted file** - no line a
    /// launcher run's log legitimately holds can approach the bound, so reaching
    /// it means the bytes on disk are not bytes a well-behaved writer wrote.
    ///
    /// **The cursor advancing past the offending region is the entire point.**
    /// The alternative — leaving the cursor parked, as an ordinary torn line
    /// does — is not a smaller failure but a permanent one: a line that cannot
    /// complete never completes, so the offset never moves again and *every
    /// later event in the run becomes invisible forever*. Stepping over loses one
    /// unparseable region; not stepping over loses the rest of the run.
    pub skipped_oversize: bool,
}

/// Read every complete line of `f` after `cursor`, leaving a torn tail unconsumed.
///
/// Three edge cases are handled deliberately, each marked at its branch: a file
/// shorter than the cursor, a file growing during the read, and a non-UTF-8 fragment.
///
/// It takes a file the caller already opened: one that must vet the handle itself
/// (type, `(dev, ino)`) opens the file once, checks it, and tails that handle, so no
/// check is separated from the read by a second open of the path (T-30-24). The
/// handle's position is moved.
pub fn tail_file(f: &mut File, mut cursor: TailCursor) -> io::Result<TailRead> {
    let len = f.metadata()?.len();

    // (a) Truncation: the file is shorter than where we left off.
    let mut restarted = false;
    if len < cursor.offset {
        cursor.offset = 0;
        restarted = true;
    }
    if len == cursor.offset {
        return Ok(TailRead {
            cursor,
            restarted,
            ..Default::default()
        });
    }

    f.seek(SeekFrom::Start(cursor.offset))?;

    // (b) Another process may be appending RIGHT NOW. Reading to end rather than
    //     reading exactly `len - offset` bytes is what tolerates the file having
    //     grown since the metadata call, and cannot fail if it shrank. `.take()`
    //     bounds the read.
    let mut buf = Vec::new();
    f.take(MAX_TAIL_BYTES).read_to_end(&mut buf)?;

    match buf.iter().rposition(|&b| b == b'\n') {
        Some(idx) => {
            let lines = buf[..=idx]
                .split(|&b| b == b'\n')
                .filter(|s| !s.is_empty())
                // (c) A non-UTF-8 fragment is skipped, never lossily mangled: a
                //     lossy conversion would silently inject U+FFFD into a
                //     payload and the corruption would be indistinguishable from
                //     content.
                .filter_map(|s| std::str::from_utf8(s).ok().map(str::to_owned))
                .collect();
            Ok(TailRead {
                lines,
                cursor: TailCursor {
                    offset: cursor.offset + idx as u64 + 1,
                },
                restarted,
                skipped_oversize: false,
            })
        }
        // A full buffer with no newline anywhere: the line cannot complete
        // within our bound. Step over it and report, or the cursor never
        // advances again and every later event is invisible forever.
        None if buf.len() as u64 >= MAX_TAIL_BYTES => Ok(TailRead {
            lines: Vec::new(),
            cursor: TailCursor {
                offset: cursor.offset + buf.len() as u64,
            },
            restarted,
            skipped_oversize: true,
        }),
        // An ordinary trailing partial line: consume nothing, leave the cursor
        // where it was, and re-read it once the writer has finished it.
        None => Ok(TailRead {
            lines: Vec::new(),
            cursor,
            restarted,
            skipped_oversize: false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::Path;

    // Every tail test below runs against a **real file** in a real temporary
    // directory, never an in-memory buffer. The property under test is about
    // file offsets, file length and end-of-file semantics; a fake would test the
    // fake. The expected values are RESEARCH §2.3's executed table, so these
    // tests transcribe a measurement rather than guess an outcome.

    fn append(path: &Path, text: &str) {
        append_bytes(path, text.as_bytes());
    }

    fn append_bytes(path: &Path, bytes: &[u8]) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("open");
        f.write_all(bytes).expect("write");
    }

    /// One tail read of the file at `path`, over a handle of its own.
    fn tail(path: &Path, cursor: TailCursor) -> TailRead {
        tail_file(&mut File::open(path).expect("open"), cursor).expect("tail")
    }

    #[test]
    fn tail_file_reads_from_an_open_handle() {
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");
        append(&journal, "{\"seq\":1}\n{\"seq\":2}\n{\"seq\":3");

        let mut file = File::open(&journal).expect("open");
        let by_handle = tail_file(&mut file, TailCursor::default()).expect("tail");
        assert_eq!(by_handle.lines, vec!["{\"seq\":1}", "{\"seq\":2}"]);
        assert_eq!(
            by_handle.cursor.offset, 20,
            "the torn tail is left unconsumed"
        );

        // The same handle keeps working after an append (one open, many reads).
        append(&journal, "}\n");
        let next = tail_file(&mut file, by_handle.cursor).expect("tail");
        assert_eq!(next.lines, vec!["{\"seq\":3}"]);

        // A handle on a file shorter than the cursor restarts from 0.
        let short = dir.path().join("short.jsonl");
        append(&short, "{\"a\":1}\n");
        let mut handle = File::open(&short).expect("open");
        let read = tail_file(&mut handle, TailCursor { offset: 99 }).expect("tail");
        assert!(read.restarted);
        assert_eq!(read.lines, vec!["{\"a\":1}"]);
    }

    #[test]
    fn two_whole_lines_are_returned_and_the_cursor_lands_past_the_last_newline() {
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");
        append(&journal, "{\"seq\":1}\n{\"seq\":2}\n");

        let read = tail(&journal, TailCursor::default());
        assert_eq!(read.lines, vec!["{\"seq\":1}", "{\"seq\":2}"]);
        // Two 10-byte lines: the next unconsumed byte is byte 20, one past the
        // final newline — and exactly the file's length, since nothing is torn.
        assert_eq!(read.cursor.offset, 20);
        assert_eq!(read.cursor.offset, journal.metadata().expect("stat").len());
        assert!(!read.restarted);
        assert!(!read.skipped_oversize);
    }

    #[test]
    fn a_partial_trailing_line_is_not_consumed_and_completes_on_the_next_read() {
        // THE most important test in this file, and the reason the tail splits on
        // bytes rather than using the standard line-iterating reader: that reader
        // treats end-of-file as a line terminator and therefore yields a TORN
        // line as if it were complete. A torn write would then be a *lost event*
        // instead of a self-healing condition — the exact failure D-13 forbids
        // and the one RESEARCH §2.1 demonstrated by measurement. The assertions
        // are written so they fail against that implementation: the torn line
        // must be absent from the first read, and must arrive complete and
        // exactly once from the second.
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");

        append(&journal, "{\"seq\":1}\n{\"seq\":2}\n");
        let first = tail(&journal, TailCursor::default());
        let cursor_before = first.cursor;

        // A torn write lands: no trailing newline yet.
        append(&journal, "{\"seq\":3,\"partial\":tr");
        let second = tail(&journal, cursor_before);
        assert!(
            second.lines.is_empty(),
            "a torn trailing line must not be yielded: {:?}",
            second.lines
        );
        assert_eq!(
            second.cursor, cursor_before,
            "the cursor must not advance one byte past an incomplete line"
        );

        // The writer finishes it; the whole line arrives exactly once.
        append(&journal, "ue}\n");
        let third = tail(&journal, second.cursor);
        assert_eq!(third.lines, vec!["{\"seq\":3,\"partial\":true}"]);
        assert_eq!(third.lines.len(), 1, "the completed line must arrive once");
        assert_eq!(third.cursor.offset, journal.metadata().expect("stat").len());

        // And a fourth read yields nothing: the line is not re-delivered.
        let fourth = tail(&journal, third.cursor);
        assert!(fourth.lines.is_empty());
    }

    #[test]
    fn a_file_that_shrank_resets_the_cursor_and_reports_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");
        append(&journal, "{\"seq\":1}\n{\"seq\":2}\n");

        let stale = TailCursor { offset: 999 };
        let read = tail(&journal, stale);
        assert!(read.restarted, "a shorter file must report a restart");
        assert_eq!(
            read.lines,
            vec!["{\"seq\":1}", "{\"seq\":2}"],
            "a reset must re-read the whole file's complete lines"
        );
        assert_eq!(read.cursor.offset, 20, "the cursor restarts from zero");
    }

    #[test]
    fn a_line_that_cannot_complete_inside_the_bound_is_stepped_over() {
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");

        // A region that fills the whole tail bound with no newline anywhere. No
        // line a run's log legitimately holds can reach this size,
        // so this only happens to a corrupted file — and the cursor MUST still
        // move, or every later event in the run is invisible forever.
        let oversize = vec![b'x'; MAX_TAIL_BYTES as usize];
        append_bytes(&journal, &oversize);

        let start = TailCursor::default();
        let read = tail(&journal, start);
        assert!(read.lines.is_empty());
        assert!(read.skipped_oversize, "stepping over must be reported");
        assert!(
            read.cursor.offset > start.offset,
            "the cursor must strictly advance, or it is parked forever: {} !> {}",
            read.cursor.offset,
            start.offset
        );
        assert_eq!(read.cursor.offset, MAX_TAIL_BYTES);

        // Having stepped over it, the reader makes progress again.
        append_bytes(&journal, b"\n{\"seq\":1}\n");
        let next = tail(&journal, read.cursor);
        assert_eq!(next.lines, vec!["{\"seq\":1}"]);
    }

    #[test]
    fn a_non_utf8_fragment_is_skipped_rather_than_mangled() {
        let dir = tempfile::tempdir().expect("temp dir");
        let journal = dir.path().join("journal.jsonl");

        append(&journal, "{\"seq\":1}\n");
        // A lone continuation byte and a truncated two-byte sequence: not valid
        // UTF-8 under any interpretation.
        append_bytes(&journal, &[0x80, 0xff, 0xc3, b'\n']);
        append(&journal, "{\"seq\":2}\n");

        let read = tail(&journal, TailCursor::default());
        assert_eq!(
            read.lines,
            vec!["{\"seq\":1}", "{\"seq\":2}"],
            "the lines around a bad fragment must still arrive"
        );
        for line in &read.lines {
            assert!(
                !line.contains('\u{fffd}'),
                "a lossy conversion would inject U+FFFD into a payload, making \
                 corruption indistinguishable from content: {line:?}"
            );
        }
        assert_eq!(read.cursor.offset, journal.metadata().expect("stat").len());
    }
}
