//! `deferred-items.md`: the entries an executor logged as out of scope, ported from
//! gsd-core 1.26.0 (`parseDeferredItemsWithStatus`, `splitGapsEntriesCore` with the
//! deferred marker set, `splitDeferredHeadingEntriesDetailed`, `bodyIsItemList`,
//! `isClosureHeading`, `extractGapEntryFields`, `rawGapEntryText`,
//! `parseDeferredTableItems`).
//!
//! The file has no template. An entry is a list item (`-`, `*`, `+` or `1.`), a
//! heading with list items under it, or a table row; an entry whose `status:` field
//! starts with the word `resolved` is closed and everything else is an open item. A lone
//! title over items that each carry a status is no entry itself, and a heading whose
//! child headings only record its closure is one entry with them (gsd-core #7046,
//! #6239). Code fences are content, never entries or fields, and a thematic break ends
//! the list.

use std::collections::{BTreeSet, HashSet};

use super::markdown::{self, scan_fenced_blocks};
use super::uat::{collect_table_rows, js_space, js_trim, line_terminator};
use super::{leading_status_keyword, status_column, AuditItem, Category, Origin};

/// Port of `parseDeferredItems`: every entry that is not resolved, as an item with
/// result `unresolved`. `None` when the fence bookkeeping outgrew its work budget (a
/// pathological file): the caller marks the file unreadable instead of clean.
pub(super) fn parse_deferred_items(lines: &[&str]) -> Option<Vec<AuditItem>> {
    let section = markdown::collect_section(
        lines,
        |heading| heading.level == 2 && is_deferred_items_heading(&heading.text),
        true,
    );
    let body = section.map_or_else(|| lines.join("\n"), |found| found.body);
    let mut names: Vec<String> = Vec::new();
    for entry in entries_of(&body)? {
        let text = raw_entry_text(&entry);
        if text.is_empty() {
            continue;
        }
        let resolved = entry_status(&entry)
            .is_some_and(|status| leading_status_keyword(&status) == "resolved");
        if !resolved {
            names.push(text);
        }
    }
    names.extend(table_items(&body));
    Some(
        names
            .into_iter()
            .map(|name| AuditItem {
                origin: Origin::Deferred,
                test: None,
                name,
                expected: None,
                result: "unresolved".to_owned(),
                category: Category::Deferred,
                reason: None,
                blocked_by: None,
                fields: None,
            })
            .collect(),
    )
}

/// `^deferred\s+items$` ignoring ASCII case, over an already trimmed heading text.
fn is_deferred_items_heading(text: &str) -> bool {
    let Some(head) = text.get(.."deferred".len()) else {
        return false;
    };
    if !head.eq_ignore_ascii_case("deferred") {
        return false;
    }
    let rest = &text["deferred".len()..];
    let after = rest.trim_start_matches(js_space);
    after.len() < rest.len() && after.eq_ignore_ascii_case("items")
}

/// One entry: its lines (carriage return removed) and, per line, whether the
/// splitter accepted it as a list opener.
#[derive(Debug, Clone, Default)]
struct Entry {
    lines: Vec<String>,
    opener: Vec<bool>,
    /// Set for entries of the heading path: the opener flags then decide which lines
    /// lose their marker before they are read as fields, and a flagged entry whose
    /// line 0 is no opener is a leaf heading (its line 0 is heading text). Unset for
    /// the list path, where only line 0 loses its marker.
    flagged: bool,
}

/// `entries` of `parseDeferredItemsWithStatus`: heading-delimited when the body has
/// headings, else list-delimited.
fn entries_of(body: &str) -> Option<Vec<Entry>> {
    let lines: Vec<&str> = body.split('\n').collect();
    let work = Work::for_lines(lines.len());
    match split_heading_entries(&lines, &work)? {
        Some(entries) => Some(entries),
        None => split_list_entries(&lines, &work),
    }
}

// ---------------------------------------------------------------------------------
// Markers
// ---------------------------------------------------------------------------------

/// `^(\s*)(?:[-*+]|\d{1,9}\.)[ \t]`: the leading whitespace and the marker token.
fn match_open(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start_matches(js_space);
    let indent = &line[..line.len() - rest.len()];
    let token_len = match rest.as_bytes().first()? {
        b'-' | b'*' | b'+' => 1,
        b'0'..=b'9' => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 9 || rest.as_bytes().get(digits) != Some(&b'.') {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    matches!(rest.as_bytes().get(token_len), Some(b' ' | b'\t'))
        .then(|| (indent, &rest[..token_len]))
}

/// `line.replace(strip, '$2')`'s capture: `^(\s*)MARKER[ \t]+(.*?)\r?$`.
fn strip_marker(line: &str) -> Option<&str> {
    let (indent, token) = match_open(line)?;
    let rest = &line[indent.len() + token.len()..];
    let text = rest.trim_start_matches([' ', '\t']);
    let text = text.strip_suffix('\r').unwrap_or(text);
    (!text.contains(line_terminator)).then_some(text)
}

/// Leading width in CommonMark columns: a tab advances to the next multiple of four.
fn indent_of(indent: &str) -> usize {
    let mut column = 0;
    for ch in indent.chars() {
        match ch {
            ' ' => column += 1,
            '\t' => column += 4 - (column % 4),
            _ => break,
        }
    }
    column
}

/// [`indent_of`] a whole line.
fn line_indent(line: &str) -> usize {
    indent_of(&line[..line.len() - line.trim_start_matches([' ', '\t']).len()])
}

/// The run level of a line: every indent at or shallower than the list's base is the
/// one top level.
fn level_of(line: &str, base: Option<usize>) -> usize {
    let width = line_indent(line);
    match base {
        Some(base) if width <= base => base,
        _ => width,
    }
}

/// `^[ \t]*([-*+_])(?:[ \t]*\1){2,}[ \t]*$`.
fn is_thematic_break(line: &str) -> bool {
    let rest = line.trim_start_matches([' ', '\t']);
    let Some(first) = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '-' | '*' | '+' | '_'))
    else {
        return false;
    };
    let mut count = 0;
    for ch in rest.chars() {
        if ch == first {
            count += 1;
        } else if ch != ' ' && ch != '\t' {
            return false;
        }
    }
    count >= 3
}

/// `matchListOpener`: the opener's indent, refusing an ordered start above 1 where no
/// list is open at the line's level.
fn match_list_opener(line: &str, in_list: bool) -> Option<usize> {
    let (indent, token) = match_open(line)?;
    if token.as_bytes()[0].is_ascii_digit() && !in_list {
        let digits = &token[..token.len() - 1];
        if digits.parse::<u64>().map_or(true, |start| start > 1) {
            return None;
        }
    }
    Some(indent_of(indent))
}

/// `topLevelItemShape`.
fn top_level_item_shape(line: &str, base_indent: Option<usize>) -> bool {
    match_open(line)
        .is_some_and(|(indent, _)| base_indent.is_none_or(|base| indent_of(indent) <= base))
}

/// Per-indent list memory: whether a list is open at an indent.
#[derive(Default)]
struct ListRuns(BTreeSet<usize>);

impl ListRuns {
    fn at(&self, indent: usize) -> bool {
        self.0.contains(&indent)
    }
    fn opened(&mut self, indent: usize) {
        self.0.retain(|d| *d <= indent);
        self.0.insert(indent);
    }
    fn ended_at(&mut self, indent: usize) {
        self.0.retain(|d| *d < indent);
    }
    fn clear(&mut self) {
        self.0.clear();
    }
}

// ---------------------------------------------------------------------------------
// Fences
// ---------------------------------------------------------------------------------

/// `deindentedForFences`: the same lines without leading spaces and tabs.
fn deindented<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines
        .iter()
        .map(|line| line.trim_start_matches([' ', '\t']))
        .collect()
}

/// `scanFencesFrom`'s result.
struct FenceScan {
    fenced: HashSet<usize>,
    openers: HashSet<usize>,
    unterminated_from: Option<usize>,
}

impl FenceScan {
    /// Whether `line` is fence content or a delimiter.
    fn hides(&self, line: usize) -> bool {
        self.fenced.contains(&line) || self.unterminated_from.is_some_and(|from| line >= from)
    }
}

/// How many line visits the fence bookkeeping of one body may spend, in multiples of
/// its length. An honest file needs about one visit per line; a hostile one can force
/// a re-scan of the tail per line, which would be quadratic (CR-01).
const WORK_PER_LINE: usize = 8;

/// The remaining fence work of one body, shared by its nested splits.
struct Work(std::cell::Cell<usize>);

impl Work {
    fn for_lines(count: usize) -> Self {
        Work(std::cell::Cell::new(
            count
                .saturating_mul(WORK_PER_LINE)
                .saturating_add(WORK_PER_LINE * 1024),
        ))
    }

    /// Spend `visits`; `None` when the budget is gone.
    fn spend(&self, visits: usize) -> Option<()> {
        let left = self.0.get().checked_sub(visits)?;
        self.0.set(left);
        Some(())
    }
}

#[cfg(test)]
thread_local! {
    /// The fence-grammar line visits this thread may still make. Unlimited unless a
    /// test lowers it; a visit past it panics, so a quadratic rescan fails at the
    /// first visit past a linear allowance instead of running for minutes, and the
    /// bound reads no clock.
    static FENCE_VISITS_LEFT: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
}

/// Every fence scan call in this file draws here first, so the count covers all fence
/// work whether or not the `Work` budget charged it.
#[cfg(test)]
fn count_fence_visits(lines: usize) {
    FENCE_VISITS_LEFT.with(|left| {
        let rest = left
            .get()
            .checked_sub(lines)
            .expect("fence work beyond the linear allowance");
        left.set(rest);
    });
}

/// The de-indented lines of one body, scanned for fences on demand.
struct Fences<'a> {
    deindented: Vec<&'a str>,
    work: &'a Work,
}

impl<'a> Fences<'a> {
    fn new(lines: &[&'a str], work: &'a Work) -> Self {
        Fences {
            deindented: deindented(lines),
            work,
        }
    }

    /// `scanFencesFrom`: a scan of the lines `from..to` that starts closed at `from`.
    /// `None` when the work budget is spent.
    fn scan(&self, from: usize, to: usize) -> Option<FenceScan> {
        let mut scan = FenceScan {
            fenced: HashSet::new(),
            openers: HashSet::new(),
            unterminated_from: None,
        };
        let part = self.deindented.get(from..to).unwrap_or(&[]);
        self.work.spend(part.len())?;
        #[cfg(test)]
        count_fence_visits(part.len());
        for block in scan_fenced_blocks(part) {
            let open = block.open_line + from;
            scan.openers.insert(open);
            match block.close_line {
                None => {
                    scan.unterminated_from = Some(open);
                    break;
                }
                Some(close) => scan.fenced.extend(open..=close + from),
            }
        }
        Some(scan)
    }
}

/// `fencedLineSet`: the fenced lines of one entry, delimiters included.
fn fenced_line_set(lines: &[&str]) -> HashSet<usize> {
    let mut fenced = HashSet::new();
    #[cfg(test)]
    count_fence_visits(lines.len());
    for block in scan_fenced_blocks(&deindented(lines)) {
        let last = block.close_line.unwrap_or(lines.len().saturating_sub(1));
        fenced.extend(block.open_line..=last);
    }
    fenced
}

// ---------------------------------------------------------------------------------
// Splitting
// ---------------------------------------------------------------------------------

/// `splitGapsEntriesCore` with the deferred markers: entries on top-level list
/// openers.
fn split_list_entries(lines: &[&str], work: &Work) -> Option<Vec<Entry>> {
    let fences = Fences::new(lines, work);
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    let mut base_indent: Option<usize> = None;
    let mut runs = ListRuns::default();
    let mut scan = fences.scan(0, lines.len())?;
    let mut blank_seen = false;
    for (idx, raw) in lines.iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if scan.unterminated_from.is_some_and(|from| idx > from)
            && top_level_item_shape(line, base_indent)
        {
            scan = fences.scan(idx, lines.len())?;
        }
        if scan.hides(idx) {
            if scan.openers.contains(&idx) {
                runs.ended_at(level_of(line, base_indent));
            }
            if let Some(entry) = current.as_mut() {
                entry.lines.push(line.to_owned());
                entry.opener.push(false);
            }
            continue;
        }
        if is_thematic_break(line) {
            entries.extend(current.take());
            runs.clear();
            blank_seen = false;
            continue;
        }
        let opener = match_list_opener(line, runs.at(level_of(line, base_indent)));
        if let Some(indent) = opener {
            let base = *base_indent.get_or_insert(indent);
            runs.opened(level_of(line, base_indent));
            if indent <= base {
                entries.extend(current.take());
                current = Some(Entry {
                    lines: vec![line.to_owned()],
                    opener: vec![true],
                    flagged: false,
                });
                blank_seen = false;
                continue;
            }
        }
        if let Some(entry) = current.as_mut() {
            entry.lines.push(line.to_owned());
            entry.opener.push(opener.is_some());
            let blank = js_trim(line).is_empty();
            if !blank && blank_seen && opener.is_none() {
                runs.ended_at(level_of(line, base_indent));
            }
            blank_seen = opener.is_none() && blank;
        }
    }
    entries.extend(current);
    Some(entries)
}

/// Add a line to the open entry, or to the pending list-shaped region.
fn push_line(current: &mut Option<Entry>, pending: &mut Vec<String>, line: &str, opener: bool) {
    match current.as_mut() {
        Some(entry) => {
            entry.lines.push(line.to_owned());
            entry.opener.push(opener);
        }
        None => pending.push(line.to_owned()),
    }
}

/// What a heading does to the walk of [`split_heading_entries`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeadingRole {
    /// Opens an entry of its own.
    Leaf,
    /// Other entries sit under it: its headings, or the items of a title's list.
    Container,
    /// Records the closure of the heading above it and belongs to that entry.
    Absorbed,
}

/// `isClosureHeading`: the word `Resolution`, `Resolved` or `Closure`, optionally with a
/// colon or dash and a version or date after it, emphasis or code marks around it. Free
/// text after the word makes it a heading of its own (`Resolved — 2 blockers still open`).
fn is_closure_heading(text: &str) -> bool {
    let text = text.trim_matches(['*', '_', '`']);
    let Some(rest) = ["resolution", "resolved", "closure"]
        .iter()
        .find_map(|word| {
            text.get(..word.len())
                .filter(|head| head.eq_ignore_ascii_case(word))
                .map(|_| &text[word.len()..])
        })
    else {
        return false;
    };
    let rest = rest
        .trim_start_matches(js_space)
        .strip_prefix([':', '\u{2013}', '\u{2014}', '-'])
        .unwrap_or(rest);
    if rest.is_empty() {
        return true;
    }
    let reference = rest.trim_start_matches(js_space);
    let reference = reference.strip_prefix('(').unwrap_or(reference);
    let reference = reference.strip_prefix(['v', 'V']).unwrap_or(reference);
    let reference = reference.strip_suffix(')').unwrap_or(reference);
    reference.starts_with(|c: char| c.is_ascii_digit())
        && reference
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'/'))
}

/// `bodyIsItemList`: whether the lines `from..to` are a list of items rather than the
/// fields of one: two or more top-level bullets, none of them a field line, at least two
/// with a nested `status:` of their own. `None` when the work budget is spent.
fn body_is_item_list(lines: &[&str], fences: &Fences<'_>, from: usize, to: usize) -> Option<bool> {
    let scan = fences.scan(from, to)?;
    let mut runs = ListRuns::default();
    let mut blank_seen = false;
    let mut body_base: Option<usize> = None;
    let mut bullets: Vec<(usize, usize)> = Vec::new();
    for (i, raw) in lines.iter().enumerate().take(to).skip(from) {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if scan.hides(i) {
            if scan.openers.contains(&i) {
                runs.ended_at(level_of(line, body_base));
            }
            continue;
        }
        if is_thematic_break(line) {
            runs.clear();
            blank_seen = false;
            continue;
        }
        if line.trim_start_matches(js_space).starts_with('|') {
            continue;
        }
        let blank = js_trim(line).is_empty();
        if let Some(indent) = match_list_opener(line, runs.at(level_of(line, body_base))) {
            body_base.get_or_insert(indent);
            runs.opened(level_of(line, body_base));
            bullets.push((i, line_indent(line)));
        } else if blank_seen && !blank {
            runs.ended_at(level_of(line, body_base));
        }
        blank_seen = blank;
    }
    let shallowest = bullets.iter().map(|(_, indent)| *indent).min();
    let top: Vec<usize> = bullets
        .iter()
        .filter(|(_, indent)| Some(*indent) == shallowest)
        .map(|(line, _)| *line)
        .collect();
    if top.len() < 2
        || top
            .iter()
            .any(|line| field_of(lines[*line], true).is_some())
    {
        return Some(false);
    }
    let with_status = top
        .iter()
        .enumerate()
        .filter(|(n, bullet)| {
            let stop = top.get(n + 1).copied().unwrap_or(to);
            (*bullet + 1..stop).any(|j| {
                !scan.hides(j)
                    && Some(line_indent(lines[j])) > shallowest
                    && field_of(lines[j], true)
                        .is_some_and(|(key, _)| key.eq_ignore_ascii_case("status"))
            })
        })
        .count();
    Some(with_status >= 2)
}

/// The role of every heading and the line its own text ends at: the next heading of any
/// level, or the end of the body.
///
/// A heading with deeper headings under it is a container, unless its direct children
/// (the shallowest level below it) all only record its closure: then it is one entry and
/// everything under it belongs to it. The walk over the deeper headings needs no budget:
/// six heading levels bound it to a handful of visits per heading.
fn heading_roles(
    lines: &[&str],
    headings: &[markdown::Heading],
    fences: &Fences<'_>,
) -> Option<std::collections::HashMap<usize, (HeadingRole, usize)>> {
    let mut roles = std::collections::HashMap::new();
    let mut absorbing: Option<usize> = None;
    for (i, heading) in headings.iter().enumerate() {
        let level = heading.level;
        let end = headings.get(i + 1).map_or(lines.len(), |next| next.line);
        if absorbing.is_some_and(|above| level > above) {
            roles.insert(heading.line, (HeadingRole::Absorbed, end));
            continue;
        }
        absorbing = None;
        let deeper = || {
            headings[i + 1..]
                .iter()
                .take_while(|next| next.level > level)
        };
        let role = match deeper().map(|next| next.level).min() {
            Some(child) => {
                if deeper()
                    .filter(|next| next.level == child)
                    .all(|next| is_closure_heading(&next.text))
                {
                    absorbing = Some(level);
                    HeadingRole::Leaf
                } else {
                    HeadingRole::Container
                }
            }
            None if headings.len() == 1
                && body_is_item_list(lines, fences, heading.line + 1, end)? =>
            {
                HeadingRole::Container
            }
            None => HeadingRole::Leaf,
        };
        roles.insert(heading.line, (role, end));
    }
    Some(roles)
}

/// `splitDeferredHeadingEntriesDetailed`: an entry per leaf heading that has a list
/// item under it, plus the list-shaped entries of the text outside any leaf.
/// `Ok(None)` (the outer `Some`) is "the body has no headings"; the outer `None` is a
/// spent work budget.
///
/// Fences are scanned up to the next heading only, which keeps a body of many headings
/// linear.
fn split_heading_entries(lines: &[&str], work: &Work) -> Option<Option<Vec<Entry>>> {
    let headings = markdown::tokenize_headings(lines);
    let Some(first) = headings.first() else {
        return Some(None);
    };
    let fences = Fences::new(lines, work);
    let roles = heading_roles(lines, &headings, &fences)?;
    let texts: std::collections::HashMap<usize, &str> = headings
        .iter()
        .map(|heading| (heading.line, heading.text.as_str()))
        .collect();
    let mut entry_end = first.line;
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    let mut has_bullet = false;
    let mut pending: Vec<String> = Vec::new();
    let mut runs = ListRuns::default();
    let mut blank_seen = false;
    let mut body_base: Option<usize> = None;
    let mut scan = fences.scan(0, entry_end)?;

    let flush_current =
        |entries: &mut Vec<Entry>, current: &mut Option<Entry>, has_bullet: &mut bool| {
            if let Some(entry) = current.take() {
                if *has_bullet {
                    entries.push(entry);
                }
            }
            *has_bullet = false;
        };
    let flush_pending = |entries: &mut Vec<Entry>, pending: &mut Vec<String>| -> Option<()> {
        if !pending.is_empty() {
            let region = pending.join("\n");
            let region_lines: Vec<&str> = region.split('\n').collect();
            entries.extend(
                split_list_entries(&region_lines, work)?
                    .into_iter()
                    .map(|entry| Entry {
                        flagged: true,
                        ..entry
                    }),
            );
        }
        pending.clear();
        Some(())
    };

    for (i, raw) in lines.iter().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(&(role, end)) = roles.get(&i) {
            if role != HeadingRole::Absorbed {
                flush_current(&mut entries, &mut current, &mut has_bullet);
                flush_pending(&mut entries, &mut pending)?;
            }
            runs.clear();
            blank_seen = false;
            body_base = None;
            entry_end = end;
            scan = fences.scan(i + 1, entry_end)?;
            match role {
                HeadingRole::Absorbed => push_line(&mut current, &mut pending, line, false),
                HeadingRole::Leaf => {
                    let text = texts.get(&i).copied().unwrap_or_default();
                    current = Some(Entry {
                        lines: vec![text.to_owned()],
                        opener: vec![false],
                        flagged: true,
                    });
                    has_bullet = false;
                }
                HeadingRole::Container => {}
            }
            continue;
        }
        if scan.unterminated_from.is_some_and(|from| i > from)
            && top_level_item_shape(line, body_base)
        {
            scan = fences.scan(i, entry_end)?;
        }
        if scan.hides(i) {
            if scan.openers.contains(&i) {
                runs.ended_at(level_of(line, body_base));
            }
            push_line(&mut current, &mut pending, line, false);
            continue;
        }
        if is_thematic_break(line) {
            runs.clear();
            blank_seen = false;
            push_line(&mut current, &mut pending, line, false);
            continue;
        }
        if line.trim_start_matches(js_space).starts_with('|') {
            continue;
        }
        if current.is_some() {
            let opener = match_list_opener(line, runs.at(level_of(line, body_base)));
            push_line(&mut current, &mut pending, line, opener.is_some());
            if let Some(indent) = opener {
                has_bullet = true;
                body_base.get_or_insert(indent);
                runs.opened(level_of(line, body_base));
            } else if blank_seen && !js_trim(line).is_empty() {
                runs.ended_at(level_of(line, body_base));
            }
            blank_seen = js_trim(line).is_empty();
        } else {
            push_line(&mut current, &mut pending, line, false);
        }
    }
    flush_current(&mut entries, &mut current, &mut has_bullet);
    flush_pending(&mut entries, &mut pending)?;
    Some(Some(entries))
}

// ---------------------------------------------------------------------------------
// Fields and names
// ---------------------------------------------------------------------------------

/// Whether line `idx` of an entry carries a marker to strip before it is read.
fn strips_marker_at(entry: &Entry, idx: usize) -> bool {
    if entry.flagged {
        entry.opener.get(idx).copied().unwrap_or(false)
    } else {
        idx == 0
    }
}

/// `parseGapEntryFieldLine`: the `key: value` of one line, a bolded key
/// (`**Status:**`) lower-cased, a double-quoted value unquoted.
fn field_of(raw: &str, strip: bool) -> Option<(String, String)> {
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    let bare = if strip {
        strip_marker(line).unwrap_or_else(|| js_trim(line))
    } else {
        js_trim(line)
    };
    let stars = bare.bytes().take_while(|b| *b == b'*').count();
    let mut content = bare.to_owned();
    if stars > 0 {
        let rest = &bare[stars..];
        let key_len = key_len(rest);
        let after = &rest[key_len..];
        if key_len > 0 && after.starts_with(':') {
            let tail = after[1..].trim_start_matches('*');
            if after[1..].starts_with('*') {
                content = format!("{}:{}", rest[..key_len].to_lowercase(), tail);
            }
        }
    }
    let length = key_len(&content);
    if length == 0 || !content[length..].starts_with(':') {
        return None;
    }
    let value = js_trim(content[length + 1..].trim_start_matches(js_space));
    if value.contains(line_terminator) {
        return None;
    }
    let value = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    };
    Some((content[..length].to_owned(), value.to_owned()))
}

/// The length of a leading `[A-Za-z_][A-Za-z0-9_-]*`, 0 when there is none.
fn key_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    if !bytes
        .first()
        .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
    {
        return 0;
    }
    bytes
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
        .count()
}

/// `extractGapEntryFields(...).status`: the first `status` field outside any fence.
fn entry_status(entry: &Entry) -> Option<String> {
    let refs: Vec<&str> = entry.lines.iter().map(String::as_str).collect();
    let leaf = entry.flagged && entry.opener.first() == Some(&false);
    let fenced = if leaf {
        // A heading's text is not a Markdown line: it must not open a fence.
        let mut view = refs.clone();
        if let Some(first) = view.first_mut() {
            *first = "";
        }
        fenced_line_set(&view)
    } else {
        fenced_line_set(&refs)
    };
    for (idx, line) in entry.lines.iter().enumerate() {
        if fenced.contains(&idx) {
            continue;
        }
        if let Some((key, value)) = field_of(line, strips_marker_at(entry, idx)) {
            if key == "status" {
                return Some(value);
            }
        }
    }
    None
}

/// `rawGapEntryText`: the entry's lines joined by a space, the marker of an accepted
/// first line removed.
fn raw_entry_text(entry: &Entry) -> String {
    let parts: Vec<&str> = entry
        .lines
        .iter()
        .enumerate()
        .map(|(idx, line)| {
            if idx == 0 && strips_marker_at(entry, 0) {
                strip_marker(line).unwrap_or(line)
            } else {
                js_trim(line)
            }
        })
        .collect();
    js_trim(&parts.join(" ")).to_owned()
}

// ---------------------------------------------------------------------------------
// Tables
// ---------------------------------------------------------------------------------

/// `parseDeferredTableItems`: the open data rows of every pipe table, their cells joined
/// with ` — `. A row is closed when the first word of its status cell is `resolved`,
/// `done` or `pass`, or when any other cell reads exactly one of them, so a description
/// such as `Done when X lands` closes nothing.
fn table_items(body: &str) -> Vec<String> {
    const CLOSED: [&str; 3] = ["resolved", "done", "pass"];
    let mut names = Vec::new();
    for table in collect_table_rows(body) {
        let status = table.header.as_deref().and_then(status_column);
        for row in table.rows {
            let closed = row.iter().enumerate().any(|(index, cell)| {
                if Some(index) == status {
                    CLOSED.contains(&leading_status_keyword(cell).as_str())
                } else {
                    CLOSED.iter().any(|word| cell.eq_ignore_ascii_case(word))
                }
            });
            if closed {
                continue;
            }
            let name = row
                .iter()
                .filter(|cell| !cell.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" \u{2014} ");
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Vec<String> {
        let lines: Vec<&str> = text.split('\n').collect();
        parse_deferred_items(&lines)
            .expect("within the fence budget")
            .into_iter()
            .map(|item| item.name)
            .collect()
    }

    #[test]
    fn every_marker_opens_an_entry() {
        let text = "## Deferred Items\n\n- dash one\n* star two\n+ plus three\n1. ordered four\n2. ordered five\n";
        assert_eq!(
            parse(text),
            [
                "dash one",
                "star two",
                "plus three",
                "ordered four",
                "ordered five"
            ]
        );
    }

    #[test]
    fn the_section_is_used_when_there_is_one_else_the_whole_file() {
        assert_eq!(
            parse("- outside\n\n## Deferred Items\n\n- inside\n\n## Other\n\n- elsewhere\n"),
            ["inside"]
        );
        assert_eq!(parse("- one\n- two\n"), ["one", "two"]);
        assert!(parse("").is_empty());
        assert!(parse("# Notes\n\nprose only\n").is_empty());
    }

    #[test]
    fn a_thematic_break_ends_the_list_and_prose_ordinals_are_not_items() {
        assert_eq!(parse("- one\n---\n- two\n"), ["one", "two"]);
        assert_eq!(parse("- - -\n- real\n"), ["real"]);
        assert!(parse("2026. was a long year\n").is_empty());
    }

    #[test]
    fn a_resolved_status_closes_an_entry() {
        let text = "- fixed thing\n  status: resolved\n- open thing\n  status: pending\n- quoted\n  status: \"Resolved\"\n";
        assert_eq!(parse(text), ["open thing status: pending"]);
    }

    #[test]
    fn heading_entries_read_fields_from_sibling_bullets() {
        let text = "## Deferred Items\n\n### Closed one\n\n- **Status:** resolved\n- **Note:** done\n\n### Open one\n\n- **Status:** open\n- **Note:** later\n";
        let names = parse(text);
        assert_eq!(names.len(), 1);
        assert!(names[0].starts_with("Open one"), "{names:?}");
    }

    #[test]
    fn a_status_inside_a_fence_does_not_resolve_an_entry() {
        let text = "- keeps open\n  ```\n  status: resolved\n  ```\n";
        assert_eq!(parse(text).len(), 1);
    }

    #[test]
    fn table_rows_are_items_unless_a_cell_says_resolved_done_or_pass() {
        let text = "| Test | Seeds | State |\n|------|-------|-------|\n| a | 1, 2 | open |\n| b | 3 | Done |\n| c | 4 | PASS |\n| d |  |  |\n";
        assert_eq!(parse(text), ["a \u{2014} 1, 2 \u{2014} open", "d"]);
    }

    #[test]
    fn a_table_reads_its_status_column_by_the_first_word_and_other_cells_whole() {
        for head in ["Status", "Result", "State", "**Status**"] {
            let text = format!(
                "| Item | {head} | Notes |\n|--|--|--|\n| a | done in 03-02 | x |\n| b | resolved-pending | x |\n| c | not resolved | x |\n| d | open | Done when X lands |\n| e | open | done |\n"
            );
            let names = parse(&text);
            assert_eq!(names.len(), 3, "{head}: {names:?}");
            for (name, item) in names.iter().zip(["b", "c", "d"]) {
                assert!(name.starts_with(item), "{head}: {name}");
            }
        }
        let no_column = "| Item | Notes |\n|--|--|\n| a | done in 03-02 |\n| b | Resolved |\n";
        assert_eq!(parse(no_column), ["a \u{2014} done in 03-02"]);
    }

    #[test]
    fn a_lone_title_over_items_with_their_own_status_is_no_entry() {
        let split = "# Phase 1 deferred items\n\n- first\n  - **Status:** open\n- second\n  - status: resolved, see 3\n- third\n  - **Status:** pending\n";
        let names = parse(split);
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].starts_with("first"), "{names:?}");
        assert!(names[1].starts_with("third"), "{names:?}");
        let title = |text: &str| {
            let names = parse(text);
            assert_eq!(names.len(), 1, "{text}: {names:?}");
            assert!(names[0].starts_with("Title"), "{text}: {names:?}");
        };
        title("# Title\n\n- first\n- second\n");
        title("# Title\n\n- first\n  - status: open\n- second\n");
        assert!(
            parse("# Title\n\n- **What:** a thing\n- **Status:** resolved\n").is_empty(),
            "one item whose fields are bullets"
        );
        let several = format!("{split}\n# Another\n\n- fourth\n");
        let names = parse(&several);
        assert_eq!(names.len(), 2, "each of several headings is one: {names:?}");
        assert!(names[1].starts_with("Another"), "{names:?}");
    }

    #[test]
    fn a_heading_whose_children_only_record_its_closure_is_one_entry() {
        let text = |status: &str, child: &str| {
            format!("### Fix login\n\n- **Status:** {status}\n\n#### {child}\n\n- The cookie is renewed.\n- Covered by a test.\n")
        };
        for child in ["Resolution (2026-11-01)", "**Resolved: v1.2**", "Closure"] {
            assert!(parse(&text("resolved", child)).is_empty(), "{child}");
            let open = parse(&text("open", child));
            assert_eq!(open.len(), 1, "{child}: {open:?}");
            assert!(open[0].contains("The cookie is renewed."), "{open:?}");
        }
        let real = parse(&text("resolved", "Resolved \u{2014} 2 blockers still open"));
        assert_eq!(real.len(), 1, "a real child is an entry: {real:?}");
        assert!(real[0].starts_with("Resolved"), "{real:?}");
    }

    #[test]
    fn the_items_are_unresolved_deferred() {
        let lines = ["- one"];
        let items = parse_deferred_items(&lines).expect("within the fence budget");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].result, "unresolved");
        assert_eq!(items[0].category, Category::Deferred);
        assert_eq!(items[0].origin, Origin::Deferred);
    }

    #[test]
    fn two_hundred_entries_are_two_hundred_items() {
        let mut text = String::from("## Deferred Items\n\n");
        for n in 1..=200 {
            text.push_str(&format!("- item {n}: something\n"));
        }
        assert_eq!(parse(&text).len(), 200);
    }

    /// Parse a hostile file under a fence-work allowance and return the result. The
    /// allowance is the `Work` budget's own formula, `WORK_PER_LINE` visits per line
    /// plus the fixed floor, plus one visit per line for the per-entry
    /// `fenced_line_set` passes (entries partition the body). Anything beyond that is
    /// the quadratic rescan of CR-01 and panics at its first visit. It counts visits,
    /// not time, so a loaded machine cannot fail it (quick 261201-bw9).
    fn parse_within_linear_fence_work(text: &str) -> Option<Vec<AuditItem>> {
        let lines: Vec<&str> = text.split('\n').collect();
        let allowance = (WORK_PER_LINE + 1) * lines.len() + WORK_PER_LINE * 1024;
        FENCE_VISITS_LEFT.with(|left| left.set(allowance));
        let parsed = parse_deferred_items(&lines);
        FENCE_VISITS_LEFT.with(|left| left.set(usize::MAX));
        parsed
    }

    #[test]
    fn a_megabyte_of_headings_does_not_rescan_the_tail_per_heading() {
        let text = "# a\n".repeat((1 << 20) / 4);
        assert!(parse_within_linear_fence_work(&text).is_some());
    }

    #[test]
    fn a_megabyte_of_fence_openers_between_list_items_terminates() {
        // An unterminated opener followed by top-level items forces a fresh scan per
        // item; the work budget turns the pathological case into "unreadable". The
        // helper's allowance proves the work stays linear while the budget ends it.
        let text = "```x\n- a\n".repeat((1 << 20) / 9);
        assert!(
            parse_within_linear_fence_work(&text).is_none(),
            "the work budget marks the hostile file unreadable"
        );
        // Under headings every scan ends at the next one, so the same shape is linear.
        let text = "# a\n\t```\n".repeat((1 << 20) / 9);
        assert!(parse_within_linear_fence_work(&text).is_some());
    }

    #[test]
    fn a_closure_heading_is_the_word_and_at_most_a_reference() {
        for closure in [
            "Resolution",
            "RESOLVED:",
            "Closure -",
            "Resolution (2026-11-01)",
            "Resolved 2026/11/01",
            "**Resolved: v1.2**",
            "Resolved: v1.2",
            "`Closure \u{2014} 1.2`",
        ] {
            assert!(is_closure_heading(closure), "{closure}");
        }
        for other in [
            "Resolved \u{2014} 2 blockers still open",
            "Resolutions",
            "Not resolved",
            "Resolved by Anna",
            "Resolved v",
            "**Resolved:** v1.2",
            "Resolved (now)",
            "",
        ] {
            assert!(!is_closure_heading(other), "{other}");
        }
    }
}
