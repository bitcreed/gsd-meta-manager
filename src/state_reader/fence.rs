//! Where frontmatter starts and ends, and how it is parsed. [`locate`] ports gsd-core's
//! `locateFrontmatterFence` without `allowPreamble`: opens with `---` at the first byte (BOM
//! tolerated), closes on `---` plus blanks, else on a longer dash line. The STATE.md reader accepts
//! more openings and shares [`scan`].

use serde_yml::Value;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fence {
    /// Excludes the line ending before the closing line; runs to the end when unclosed.
    pub body: std::ops::Range<usize>,
    pub closed: bool,
    /// The offset right behind the closing line, or the end of the text.
    pub after: usize,
}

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

/// For a caller that accepted the opening line itself; `open_end` is right behind it.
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

/// For line-scanning readers; an unclosed block runs to the end.
pub(super) fn leading_lines(text: &str) -> Option<std::str::Lines<'_>> {
    locate(text).map(|fence| text[fence.body].lines())
}

/// Retries once with [`repair_frontmatter_block`](super::state_md::repair_frontmatter_block),
/// returning the rewritten line count, else the first error.
/// A newline is added: `serde_yml` rejects a final `key:` without one.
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
