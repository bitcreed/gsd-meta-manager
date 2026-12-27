//! Which lines of a `*-REVIEW-DISPOSITION.md` are the ledger's own table rows.
//!
//! gsd-core generates a ledger as frontmatter, a title, one table and a legend, and a
//! person may write anything around them: notes, a table of his own, a fenced example.
//! [`table_rows`] ports the rule that gsd-core reads its own file by (`ledgerLines` in
//! `src/review-history.cts`, gsd-core #7394), so that a foreign `| CR-01 | … |` row never
//! counts as a finding.
//!
//! Every pass is linear in the number of lines.

use std::sync::OnceLock;

use regex::Regex;

use super::roadmap_md::closed_fences;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("static regex"))
}

/// The id of a row that opens like a ledger row, whatever its other cells hold.
pub(super) fn row_id(line: &str) -> Option<&str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let caps = re(&RE, r"^\|\s*((?:CR|BL|WR|IN)-\d+)\s*\|").captures(line)?;
    Some(caps.get(1)?.as_str())
}

/// The disposition of a ledger row in lower case: one of the four words, or `None` when
/// the line is no ledger row.
pub(super) fn row_disposition(line: &str) -> Option<&'static str> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let caps = re(
        &RE,
        r"^\|\s*(?:CR|BL|WR|IN)-\d+\s*\|[^|]*\|\s*([A-Za-z]+)\s*\|",
    )
    .captures(line)?;
    ["open", "fixed", "skipped", "deferred"]
        .into_iter()
        .find(|word| caps[1].eq_ignore_ascii_case(word))
}

fn is_title(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^# Phase .*: Code Review Disposition\s*$").is_match(line)
}

fn is_legend(line: &str) -> bool {
    line.starts_with("Dispositions: `open` (")
}

fn is_pipe(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

/// A table separator: a pipe line of dashes, colons and pipes with at least one dash.
fn is_separator(line: &str) -> bool {
    is_pipe(line)
        && line.contains('-')
        && line
            .chars()
            .all(|c| matches!(c, '-' | ':' | '|') || c.is_whitespace())
}

/// The first cell of the ledger's header, which marks a repeated header row.
fn is_finding_header(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^\s*\|\s*Finding\s*\|").is_match(line)
}

fn is_ledger_header(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(
        &RE,
        r"^\s*\|\s*Finding\s*\|\s*Severity\s*\|\s*Disposition\s*\|\s*Source\s*(\|\s*)?$",
    )
    .is_match(line)
}

/// A frontmatter block: the lines of its opening and closing `---`.
type Block = (usize, usize);

/// The closed blocks that could be the ledger's frontmatter: they start with `phase:` and
/// hold a `recorded:` or `titles:` line. A note may have been put above the block, so it
/// is looked for anywhere.
fn frontmatter_blocks(lines: &[&str]) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut open: Option<usize> = None;
    let mut marked = false;
    for (i, line) in lines.iter().enumerate() {
        if let Some(from) = open.filter(|_| line.trim_end_matches([' ', '\t']) == "---") {
            if marked {
                blocks.push((from, i));
            }
            open = None;
        }
        let starts_phase = || lines.get(i + 1).is_some_and(|l| l.starts_with("phase: "));
        if open.is_none() && *line == "---" && starts_phase() {
            open = Some(i);
            marked = false;
        } else if line.starts_with("recorded: ") || line.starts_with("titles: ") {
            marked = true;
        }
    }
    blocks
}

/// Mark the lines of `lines[from..to]` that a fence opened and closed there covers.
fn mark_fences(lines: &[&str], from: usize, to: usize, marks: &mut [bool]) {
    for (open, close) in closed_fences(&lines[from..to]) {
        marks[from + open..=from + close].fill(true);
    }
}

/// The rows of the ledger in `content`, in file order: the lines of the ledger's shape
/// between its title and its legend, and the other rows of its table (one whose
/// disposition is no known word, for example).
///
/// An unfenced line wins over a fenced one for each generated part:
///
/// - the title is one with a ledger header below it, or an unfenced one in a file without
///   a ledger header; without a title, the search starts below the frontmatter;
/// - the table is the one under the ledger's four-column header in front of the first
///   legend; when nothing in front of the legend is a ledger row, one further down;
/// - the legend is the first below the table; without one the file is read to its end.
///
/// Between them, a fence hides its lines only when it opens and closes there, and a table
/// with a header of its own and no ledger row is a person's text.
pub(super) fn table_rows(content: &str) -> Vec<&str> {
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let lines: Vec<&str> = content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    let count = lines.len();
    let at = |i: usize| lines.get(i).copied().unwrap_or("");
    let header = |i: usize| is_ledger_header(at(i)) && is_separator(at(i + 1));
    let rowed = |i: usize| header(i) && is_pipe(at(i + 2));

    let mut quoted = vec![false; count];
    mark_fences(&lines, 0, count, &mut quoted);
    let find = |from: usize, test: &dyn Fn(usize) -> bool| (from..count).find(|&i| test(i));
    let bare = |from: usize, test: &dyn Fn(usize) -> bool| find(from, &|i| !quoted[i] && test(i));
    let pick =
        |from: usize, test: &dyn Fn(usize) -> bool| bare(from, test).or_else(|| find(from, test));

    let blocks = frontmatter_blocks(&lines);
    let last_header = (0..count).rev().find(|&i| header(i));
    let titled = |i: usize| is_title(at(i)) && last_header.map_or(!quoted[i], |last| i < last);
    let title = blocks
        .iter()
        .find(|(open, _)| !quoted[*open])
        .or(blocks.first())
        .and_then(|(_, close)| pick(close + 1, &titled))
        .or_else(|| pick(0, &titled));
    let start = title.map(|i| i + 1).unwrap_or_else(|| {
        let limit = bare(0, &rowed).unwrap_or(count);
        let near = || blocks.iter().rev().filter(|(_, close)| *close < limit);
        near()
            .find(|(open, _)| !quoted[*open])
            .or_else(|| near().next())
            .map_or(0, |(_, close)| close + 1)
    });

    let legend_at = |i: usize| is_legend(at(i));
    let first_legend = pick(start, &legend_at);
    let table_before = |limit: usize| {
        [
            bare(start, &rowed),
            bare(start, &header),
            find(start, &header),
        ]
        .into_iter()
        .flatten()
        .find(|&i| i < limit)
    };
    let bound = first_legend.unwrap_or(count);
    let table = table_before(bound).or_else(|| {
        let ledger_row = |i: usize| row_disposition(at(i)).is_some();
        (!(start..bound).any(ledger_row))
            .then(|| table_before(count))
            .flatten()
    });
    let legend = table.map_or(first_legend, |table| pick(table + 2, &legend_at));
    let end = legend.unwrap_or(count);

    let mut rows = Vec::new();
    match table {
        None => place(&lines, start, end, &mut rows),
        Some(table) => {
            place(&lines, start, table, &mut rows);
            place(&lines, table + 2, end, &mut rows);
        }
    }
    rows
}

/// Collect the ledger's rows of `lines[from..to]`, table by table.
fn place<'a>(lines: &[&'a str], from: usize, to: usize, rows: &mut Vec<&'a str>) {
    if from >= to {
        return;
    }
    let mut fenced = vec![false; lines.len()];
    mark_fences(lines, from, to, &mut fenced);
    let mut i = from;
    while i < to {
        let table_end = (i..to)
            .find(|&j| !is_pipe(lines[j]) || fenced[j])
            .unwrap_or(to);
        let table = &lines[i..table_end];
        let own_header = table.len() > 1 && is_separator(table[1]);
        if !own_header || table.iter().any(|line| row_disposition(line).is_some()) {
            rows.extend(table.iter().enumerate().filter_map(|(k, line)| {
                let heads = (own_header && k == 0) || is_separator(line) || is_finding_header(line);
                (row_disposition(line).is_some() || !heads).then_some(*line)
            }));
        }
        i = table_end + 1;
    }
}
