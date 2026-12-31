//! Byte-offset tail for a launcher run's `LOG.md`; never fatal, since untrusted agent output shapes
//! the file.
//! Not `BufReader::lines()`, which yields a torn last line as complete and so loses it.
//! [`tail_file`] detects only truncation: the caller must detect a replaced file, as
//! `read_log_delta` does by `(dev, ino)`.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use super::MAX_TAIL_BYTES;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TailCursor {
    /// Byte offset of the first unconsumed byte.
    pub offset: u64,
}

#[derive(Debug, Default)]
pub struct TailRead {
    /// Complete, newline-terminated lines only.
    pub lines: Vec<String>,
    /// Advance the caller's stored cursor to this.
    pub cursor: TailCursor,
    /// The file is shorter than the cursor, so it was read from the start: drop what was gathered
    /// before.
    pub restarted: bool,
    /// A line over [`MAX_TAIL_BYTES`] (a corrupted file) was stepped over: a parked cursor would
    /// hide every later line forever.
    pub skipped_oversize: bool,
}

/// Read complete lines after `cursor`, leaving a torn tail. Takes an open file so a caller can vet
/// the handle and tail that same handle; moves its position.
pub fn tail_file(f: &mut File, mut cursor: TailCursor) -> io::Result<TailRead> {
    let len = f.metadata()?.len();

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

    // Read to end, not exactly `len - offset`, so a concurrent append or shrink cannot fail it;
    // `.take()` bounds it.
    let mut buf = Vec::new();
    f.take(MAX_TAIL_BYTES).read_to_end(&mut buf)?;

    match buf.iter().rposition(|&b| b == b'\n') {
        Some(idx) => {
            let lines = buf[..=idx]
                .split(|&b| b == b'\n')
                .filter(|s| !s.is_empty())
                // Skipped, not lossily converted: U+FFFD would be indistinguishable from content.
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
        // The line cannot complete within the bound: step over it, or the cursor never advances.
        None if buf.len() as u64 >= MAX_TAIL_BYTES => Ok(TailRead {
            lines: Vec::new(),
            cursor: TailCursor {
                offset: cursor.offset + buf.len() as u64,
            },
            restarted,
            skipped_oversize: true,
        }),
        // An ordinary partial line: consume nothing and re-read it once the writer finishes.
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

    // Real files, not buffers: the property under test is offsets, length and EOF semantics.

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
        // Two 10-byte lines: byte 20 is the file length, since nothing is torn.
        assert_eq!(read.cursor.offset, 20);
        assert_eq!(read.cursor.offset, journal.metadata().expect("stat").len());
        assert!(!read.restarted);
        assert!(!read.skipped_oversize);
    }

    #[test]
    fn a_partial_trailing_line_is_not_consumed_and_completes_on_the_next_read() {
        // Why the tail splits on bytes: a line iterator treats EOF as a terminator and yields a
        // torn line as complete, losing the event.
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

        // A corrupted region filling the whole bound with no newline: the cursor must still move.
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
