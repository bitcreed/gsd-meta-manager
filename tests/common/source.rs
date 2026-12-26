//! Reads Rust source as text, for the guard tests that look for calls in it.
//!
//! It knows brackets, strings, comments and functions, and nothing of types. Only the guards
//! that need it include it, as a module of their own.
#![allow(dead_code)] // each guard uses its part

use std::ops::Range;
use std::path::{Path, PathBuf};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Calls whose arguments run on another thread.
pub const HANDOFFS: &[&str] = &[
    "run_in_background(",
    "spawn_blocking(",
    "spawn_detached(",
    "tokio::spawn(",
    "thread::spawn(",
    "update_registry(",
    "fill(",
];

pub fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Where `needle` occurs in `code` as a whole word.
pub fn find_all(code: &str, needle: &str) -> Vec<usize> {
    let starts_word = is_word(needle.as_bytes()[0]);
    code.match_indices(needle)
        .map(|(at, _)| at)
        .filter(|&at| !starts_word || at == 0 || !is_word(code.as_bytes()[at - 1]))
        .collect()
}

/// `source` with comments, string and char literals and every non-ASCII character
/// replaced by spaces. Lines keep their place.
pub fn blank_literals(source: &str) -> String {
    let mut out: Vec<u8> = source
        .chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b' ' })
        .collect();
    let mut blank = |range: Range<usize>| {
        let end = range.end.min(out.len());
        for byte in &mut out[range.start..end] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
        end
    };
    let code: Vec<char> = source.chars().collect();
    let at = |i: usize| code.get(i).copied().unwrap_or('\0');
    let find = |from: usize, end: &[char]| {
        let rest = code.get(from..).unwrap_or_default();
        let found = rest.windows(end.len()).position(|w| w == end);
        found.map_or(code.len(), |n| from + n)
    };
    let mut i = 0;
    while i < code.len() {
        let after_word = i > 0 && (code[i - 1].is_alphanumeric() || code[i - 1] == '_');
        match code[i] {
            '/' if at(i + 1) == '/' => i = blank(i..find(i, &['\n'])),
            '/' if at(i + 1) == '*' => i = blank(i..find(i + 2, &['*', '/']) + 2),
            'r' if !after_word || (i > 0 && code[i - 1] == 'b') => {
                let hashes = (i + 1..).take_while(|&n| at(n) == '#').count();
                if at(i + 1 + hashes) == '"' {
                    let mut end = vec!['"'];
                    end.extend(std::iter::repeat_n('#', hashes));
                    i = blank(i..find(i + 2 + hashes, &end) + end.len());
                } else {
                    i += 1;
                }
            }
            '"' => {
                let mut end = i + 1;
                while end < code.len() && code[end] != '"' {
                    end += if code[end] == '\\' { 2 } else { 1 };
                }
                i = blank(i..end + 1);
            }
            '\'' if at(i + 1) == '\\' => i = blank(i..find(i + 3, &['\'']) + 1),
            '\'' if at(i + 2) == '\'' => i = blank(i..i + 3),
            _ => i += 1,
        }
    }
    String::from_utf8(out).expect("ASCII")
}

/// The end of the bracket that opens at `open`.
pub fn closing(code: &str, open: usize) -> usize {
    let mut depth = 0;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ => continue,
        }
        if depth == 0 {
            return at + 1;
        }
    }
    code.len()
}

/// The end of the item, statement or argument that starts at `from`: its block, or the
/// first `;` or `,` outside of brackets, or the end of what it stands in.
pub fn end_of(code: &str, from: usize, at_block: bool) -> usize {
    let mut at = from;
    while let Some(&byte) = code.as_bytes().get(at) {
        match byte {
            b'{' if at_block => return closing(code, at),
            b'(' | b'[' | b'{' => at = closing(code, at),
            b')' | b']' | b'}' | b';' | b',' => return at + usize::from(byte == b';'),
            _ => at += 1,
        }
    }
    code.len()
}

/// `code` without the items under `#[cfg(test)]`.
pub fn without_tests(mut code: String) -> String {
    for at in find_all(&code.clone(), "#[cfg(test)]") {
        let mut start = at + "#[cfg(test)]".len();
        while code[start..].trim_start().starts_with("#[") {
            start += code[start..].find('[').expect("just seen");
            start = closing(&code, start);
        }
        let end = end_of(&code, start, true);
        let blank: String = code[at..end]
            .chars()
            .map(|c| if c == '\n' { '\n' } else { ' ' })
            .collect();
        code.replace_range(at..end, &blank);
    }
    code
}

/// The functions in `code` with a body.
pub fn functions(code: &str) -> Vec<(String, Range<usize>)> {
    let mut found = Vec::new();
    for at in find_all(code, "fn ") {
        let name: String = code[at + 3..]
            .chars()
            .take_while(|&c| c.is_ascii() && is_word(c as u8))
            .collect();
        // A comma does not end it: `-> Result<(), Error>`.
        let mut body = at;
        while let Some(&byte) = code.as_bytes().get(body) {
            match byte {
                b'(' | b'[' => body = closing(code, body),
                b'{' | b';' | b'}' => break,
                _ => body += 1,
            }
        }
        if !name.is_empty() && code[body..].starts_with('{') {
            found.push((name, at..closing(code, body)));
        }
    }
    found
}

/// The parts of `code` that run on another thread, and in those the parts that run on the
/// UI thread again.
pub fn handed_off(code: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let away: Vec<Range<usize>> = HANDOFFS
        .iter()
        .flat_map(|name| {
            let ends = |at: usize| at..closing(code, at + name.len() - 1);
            find_all(code, name).into_iter().map(ends)
        })
        .collect();
    let mut back = Vec::new();
    // The answer of a job, whatever it calls its argument.
    for at in find_all(code, "Box::new(") {
        let boxed = &code[at..closing(code, at + "Box::new".len())];
        let Some(first) = boxed.find('|') else {
            continue;
        };
        let is_closure = matches!(boxed["Box::new(".len()..first].trim(), "" | "move");
        let arguments = boxed[first + 1..].find('|').unwrap_or_default();
        if is_closure && arguments > 0 {
            back.push(at + first..end_of(code, at + first + arguments + 2, false));
        }
    }
    for argument in ["ctx", "cache", "app"] {
        for at in find_all(code, argument) {
            let opened = code[..at].trim_end().ends_with('|');
            let Some(bar) = code[at..].find('|') else {
                continue;
            };
            let arguments = &code[at + argument.len()..at + bar];
            if opened && (arguments.is_empty() || arguments.starts_with([',', ':'])) {
                back.push(at..end_of(code, at + bar + 1, false));
            }
        }
    }
    (away, back)
}

pub fn rust_files(path: &Path, into: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).expect("a source directory") {
            rust_files(&entry.expect("an entry").path(), into);
        }
    } else if path.extension().is_some_and(|ext| ext == "rs") {
        into.push(path.to_path_buf());
    }
}

pub fn sources(below: &[&str]) -> Vec<(String, String)> {
    let root = Path::new(ROOT);
    let mut files = Vec::new();
    for path in below {
        rust_files(&root.join(path), &mut files);
    }
    files.sort();
    let read = |path: PathBuf| {
        let name = path.strip_prefix(root).expect("below the root");
        let name = name.to_string_lossy().replace('\\', "/");
        (name, std::fs::read_to_string(&path).expect("a source file"))
    };
    files.into_iter().map(read).collect()
}
