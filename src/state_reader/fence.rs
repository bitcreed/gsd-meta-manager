//! Where a file's YAML frontmatter starts and ends, and how its block is parsed: one
//! rule for STATE.md, phase reports, plans and the inbox files.
//!
//! [`locate`] is a port of gsd-core's `locateFrontmatterFence` without its
//! `allowPreamble` option: the block opens only at the first byte (one byte order mark
//! is tolerated) with a line that is exactly `---`, and closes at the first line that
//! is `---` plus blanks. A line of four or more dashes closes a block that has no such
//! line. The reader of STATE.md accepts more opening lines than [`locate`] and shares the
//! closing rule, [`scan`].

use serde_yml::Value;

/// Where a frontmatter block sits inside a text.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fence {
    /// Byte range between the opening and the closing line, without the line ending in
    /// front of the closing one. Reaches to the end of the text when the block never
    /// closes.
    pub body: std::ops::Range<usize>,
    pub closed: bool,
    /// The offset right behind the closing line, or the end of the text.
    pub after: usize,
}

/// The leading frontmatter block of `text`, or `None` when no block opens there.
pub(super) fn locate(text: &str) -> Option<Fence> {
    let start = if text.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let after = &text[start..];
    let open_len = if after.starts_with("---\r\n") {
        5
    } else if after.starts_with("---\n") {
        4
    } else {
        return None;
    };
    Some(scan(text, start + open_len))
}

/// The block of `text` whose first line starts at `open_end`, right behind the opening
/// line. For a caller that has accepted the opening line itself.
pub(super) fn scan(text: &str, open_end: usize) -> Fence {
    let bytes = text.as_bytes();
    let strict = |line: &str| line.strip_prefix("---").is_some_and(only_blanks);
    let lenient = |line: &str| {
        let dashes = line.bytes().take_while(|b| *b == b'-').count();
        dashes >= 4 && only_blanks(&line[dashes..])
    };
    let closed_at = |line_start: usize, after: usize| {
        let mut body_end = open_end;
        if line_start > open_end {
            body_end = line_start - 1;
            if body_end > open_end && bytes[body_end - 1] == b'\r' {
                body_end -= 1;
            }
        }
        Fence {
            body: open_end..body_end,
            closed: true,
            after,
        }
    };
    let mut lenient_at: Option<(usize, usize)> = None;
    let mut line_start = open_end;
    while line_start <= text.len() {
        let newline = text[line_start..].find('\n').map(|n| n + line_start);
        let line_end = match newline {
            Some(n) if n > line_start && bytes[n - 1] == b'\r' => n - 1,
            Some(n) => n,
            None => text.len(),
        };
        let next = newline.map_or(text.len(), |n| n + 1);
        let line = &text[line_start..line_end];
        if strict(line) {
            return closed_at(line_start, next);
        }
        if lenient_at.is_none() && lenient(line) {
            lenient_at = Some((line_start, next));
        }
        if newline.is_none() {
            break;
        }
        line_start = next;
    }
    if let Some((line_start, next)) = lenient_at {
        return closed_at(line_start, next);
    }
    Fence {
        body: open_end..text.len(),
        closed: false,
        after: text.len(),
    }
}

pub(super) fn only_blanks(rest: &str) -> bool {
    rest.chars().all(|c| c == ' ' || c == '\t')
}

/// The lines of the leading block, or of the rest of the text when it never closes, for
/// the readers that scan lines instead of parsing. `None` when no block opens.
pub(super) fn leading_lines(text: &str) -> Option<std::str::Lines<'_>> {
    locate(text).map(|fence| text[fence.body].lines())
}

/// Parse a block body, with one [`repair_frontmatter_block`] retry when it is not YAML.
/// Returns the value and how many lines the repair rewrote (0 for a clean parse), or
/// the error of the first attempt.
///
/// The body has no final newline, and `serde_yml` rejects a last `key:` without one, so
/// a newline is added.
///
/// [`repair_frontmatter_block`]: super::state_md::repair_frontmatter_block
pub(super) fn parse(body: &str) -> Result<(Value, u32), serde_yml::Error> {
    let body = format!("{body}\n");
    let first = match serde_yml::from_str(&body) {
        Ok(value) => return Ok((value, 0)),
        Err(error) => error,
    };
    super::state_md::repair_frontmatter_block(&body)
        .and_then(|(repaired, lines)| Some((serde_yml::from_str(&repaired).ok()?, lines)))
        .ok_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(text: &str) -> Option<(&str, bool)> {
        locate(text).map(|fence| (&text[fence.body], fence.closed))
    }

    #[test]
    fn a_block_is_absent_open_or_closed() {
        for absent in [
            "",
            "# no block\n",
            "---",
            "---foo\n---\n",
            "--- \na: 1\n---\n",
            "\n---\na: 1\n---\n",
            " ---\na: 1\n---\n",
        ] {
            assert_eq!(body(absent), None, "{absent:?}");
        }
        assert_eq!(body("---\na: 1\n"), Some(("a: 1\n", false)));
        assert_eq!(
            body("---\na: 1\nb: 2\n---\nbody\n---\n"),
            Some(("a: 1\nb: 2", true))
        );
        assert_eq!(body("---\n---\nbody"), Some(("", true)));
        assert_eq!(
            body("\u{feff}---\r\na: 1\r\n---\r\nbody"),
            Some(("a: 1", true))
        );
    }

    #[test]
    fn only_a_line_of_its_own_closes_a_block() {
        assert_eq!(
            body("---\na: 1\n---foo\n--- foo\nb: 2\n  ---\nc: 3\n--- \t\n"),
            Some(("a: 1\n---foo\n--- foo\nb: 2\n  ---\nc: 3", true))
        );
    }

    #[test]
    fn a_lenient_closer_is_used_only_without_a_strict_one() {
        assert_eq!(body("---\na: 1\n-----\nbody\n"), Some(("a: 1", true)));
        assert_eq!(
            body("---\na: 1\n-----\nb: 2\n---\n"),
            Some(("a: 1\n-----\nb: 2", true)),
            "the strict closer wins"
        );
    }

    #[test]
    fn the_text_behind_the_block_starts_after_the_closing_line() {
        for (text, rest) in [
            ("---\na: 1\n---\nbody\n", "body\n"),
            ("---\r\na: 1\r\n---\r\nbody\r\n", "body\r\n"),
            ("---\n---\nbody\n", "body\n"),
            ("---\na: 1\n-----\nbody\n", "body\n"),
            ("---\na: 1\n---", ""),
            ("---\na: 1\nnever closed\n", ""),
        ] {
            assert_eq!(&text[locate(text).unwrap().after..], rest, "{text:?}");
        }
    }

    #[test]
    fn an_empty_last_key_parses_and_a_colon_is_repaired_once() {
        let (value, repaired) = parse("status: passed\ngaps:").unwrap();
        assert_eq!(value.get("status").and_then(Value::as_str), Some("passed"));
        assert_eq!(repaired, 0);
        let (value, repaired) = parse("score: 5/5: all verified").unwrap();
        assert_eq!(
            value.get("score").and_then(Value::as_str),
            Some("5/5: all verified")
        );
        assert_eq!(repaired, 1);
        assert!(parse("").is_ok_and(|(value, _)| value.is_null()));
        assert!(parse("status: [unclosed").is_err());
    }
}
