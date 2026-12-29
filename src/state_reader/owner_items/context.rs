//! Layer A for CONTEXT open questions: a port of gsd-core 1.26.0's
//! `deriveOpenQuestions`, `deriveOpenQuestionsDigest` and `scanContextQuestions`
//! (`audit.cts`) with `sanitizeForDisplay` (`security.cts`), for the `audit-open` oracle
//! (Phase 35, D-04, D-10).
//!
//! # Numbered facts
//!
//! 1. **Which questions.** A non-empty frontmatter `open_questions` list wins, each
//!    entry as a FAILSAFE string (an entry that is not a scalar reads as the empty
//!    string) through [`sanitize_for_display`]. Otherwise the first level-2 heading
//!    whose trimmed, lower-cased text starts with `open questions` opens a
//!    level-bounded section. A body that is empty or only `none` (any case) holds no
//!    questions. Else every trimmed line is kept when it is not empty, not a bare `-`
//!    or `*`, and starts with `-`, `*` or an ASCII digit or contains `?`.
//! 2. **Sanitizing.** Invisible characters are stripped, role tags and instruction
//!    markers are neutralized and lines that mimic a protocol leak are dropped from
//!    a question (the question itself stays, possibly empty, as upstream keeps it).
//! 3. **Digest.** `sha256` over the concatenation of `<len>:<question>` where `<len>`
//!    counts UTF-16 code units (JavaScript's `String.length`), over the complete
//!    sanitized list. A file whose `audit_acknowledged.questions_digest` equals it is
//!    acknowledged.
//! 4. **Which files.** Every real subdirectory of each tree's `phases/` (the root and
//!    every workstream, no milestone filter) and every archived phase directory of
//!    the root and all workstreams. Names containing `-CONTEXT` and ending in `.md`
//!    (a `*-CONTEXT-DRAFT.md` too), read through the size cap. An active one may link to
//!    another file of the planning tree, an archived one stays in its phase directory
//!    ([`contained_by_scope`]). A file without questions is omitted.
//! 5. **Fail-safe, beyond upstream.** A file that cannot be read stays in the list
//!    marked unreadable (upstream skips it).

use std::path::Path;
use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_yml::{Mapping, Value};
use sha2::{Digest, Sha256};

use super::scan::{
    archived_targets, contained_by_scope, open_checked, phase_of_dir, posix_relative, read_text,
    subdirectories, Target,
};
use super::uat::js_trim;
use super::{frontmatter, markdown, ContextEntry, ContextFile, ParseCache, Scope, CONTEXT_CACHE};
use crate::state_reader::ProjectState;

/// What the text of one CONTEXT document alone determines.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedContext {
    pub questions: Vec<String>,
    /// Top-level question entries (Layer B, D-18).
    pub entries: Vec<ContextEntry>,
    pub status: String,
    pub updated: Option<chrono::DateTime<chrono::Utc>>,
    pub acknowledged: bool,
}

/// JavaScript's `\s` as a regex class body.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \x{a0}\x{1680}\x{2000}-\x{200a}\x{2028}\x{2029}\x{202f}\x{205f}\x{3000}\x{feff}";

/// `word` matched ignoring ASCII case only (a JavaScript regex without the `u` flag
/// folds nothing else), spelled as one class per letter.
fn ascii_ci(word: &str) -> String {
    word.chars()
        .map(|c| {
            if c.is_ascii_alphabetic() {
                format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
            } else {
                c.to_string()
            }
        })
        .collect()
}

struct Sanitizers {
    invisible: Regex,
    role_tag: Regex,
    marker: Regex,
    llama: Regex,
    leak_to: Regex,
    leak_token: Regex,
}

static SANITIZERS: LazyLock<Sanitizers> = LazyLock::new(|| {
    let roles = format!(
        "(?:{}|{}|{}|{})",
        ascii_ci("system"),
        ascii_ci("assistant"),
        ascii_ci("human"),
        ascii_ci("user")
    );
    let leak_roles = format!(
        "(?:{}|{}|{})",
        ascii_ci("assistant"),
        ascii_ci("user"),
        ascii_ci("system")
    );
    let build = |pattern: String| Regex::new(&pattern).expect("a valid static pattern");
    Sanitizers {
        invisible: build("[\\x{200B}-\\x{200F}\\x{2028}-\\x{202F}\\x{FEFF}\\x{00AD}]".to_owned()),
        role_tag: build(format!("<(/?)[{JS_SPACE}]*{roles}[{JS_SPACE}]*>")),
        marker: build(format!(
            "\\[(/?)({}|{})\\]",
            ascii_ci("system"),
            ascii_ci("inst")
        )),
        llama: build(format!(
            "<</?[{JS_SPACE}]*{}[{JS_SPACE}]*>>",
            ascii_ci("sys")
        )),
        leak_to: build(format!(
            "^[{JS_SPACE}]*{leak_roles}[{JS_SPACE}]+to=[^:{JS_SPACE}]+:[^\\n]+$"
        )),
        leak_token: build(format!(
            "^[{JS_SPACE}]*<\\|{leak_roles}[^|]*\\|>[{JS_SPACE}]*$"
        )),
    }
});

/// `sanitizeForDisplay`: zero-width characters stripped, role tags and `[SYSTEM]` /
/// `[INST]` / `<<SYS>>` markers neutralized, protocol-leak lines dropped.
pub(super) fn sanitize_for_display(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let rules = &*SANITIZERS;
    let text = rules.invisible.replace_all(text, "");
    let text = rules
        .role_tag
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            format!("＜{}system-text＞", &caps[1])
        });
    let text = rules
        .marker
        .replace_all(&text, |caps: &regex::Captures<'_>| {
            format!("[{}{}-TEXT]", &caps[1], caps[2].to_ascii_uppercase())
        });
    let text = rules.llama.replace_all(&text, "«SYS-TEXT»");
    text.split('\n')
        .filter(|line| !rules.leak_to.is_match(line) && !rules.leak_token.is_match(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The untrimmed body of the first level-2 section whose heading starts with `open
/// questions`; `None` without one, or when the body is empty or only `none`.
fn open_questions_body(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.split('\n').collect();
    let section = markdown::collect_section(
        &lines,
        |heading| {
            heading.level == 2
                && heading
                    .text
                    .trim()
                    .to_lowercase()
                    .starts_with("open questions")
        },
        true,
    )?;
    let body = js_trim(&section.body);
    (!body.is_empty() && !body.eq_ignore_ascii_case("none")).then_some(section.body)
}

/// `deriveOpenQuestions`: the complete, sanitized question list of a document.
pub(super) fn derive_open_questions(text: &str, fm: &Mapping) -> Vec<String> {
    let mut questions = Vec::new();
    if let Some(Value::Sequence(entries)) = fm.get("open_questions") {
        questions = entries
            .iter()
            .map(|entry| {
                sanitize_for_display(&frontmatter::failsafe_str(entry).unwrap_or_default())
            })
            .collect();
    }
    if !questions.is_empty() {
        return questions;
    }
    let Some(body) = open_questions_body(text) else {
        return questions;
    };
    let body = js_trim(&body);
    body.split('\n')
        .map(js_trim)
        .filter(|line| !line.is_empty() && *line != "-" && *line != "*")
        .filter(|line| {
            line.starts_with(['-', '*'])
                || line.starts_with(|c: char| c.is_ascii_digit())
                || line.contains('?')
        })
        .map(sanitize_for_display)
        .collect()
}

/// Whether a line is a markdown horizontal rule (`---`, `***`, `___`, spaces allowed).
fn is_rule(line: &str) -> bool {
    let mut marks = line.chars().filter(|c| !c.is_whitespace());
    let Some(first) = marks.next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && marks.clone().all(|c| c == first) && marks.count() >= 2
}

/// Whether a line is an ATX heading (`#` to `######` then a space or the end).
fn is_atx_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes)
        && line[hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
}

/// The indent (in characters) of a list line, `None` for any other line: a bullet
/// (`-`, `*`, `+`) or a number with `.` or `)`, then whitespace.
fn list_indent(line: &str) -> Option<usize> {
    let rest = line.trim_start_matches(char::is_whitespace);
    let indent = line.chars().count() - rest.chars().count();
    let after = if let Some(after) = rest.strip_prefix(['-', '*', '+']) {
        after
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest[digits..].strip_prefix(['.', ')'])?
    };
    after.starts_with(char::is_whitespace).then_some(indent)
}

fn entry_of(lines: &[String]) -> ContextEntry {
    let first_line = lines.first().cloned().unwrap_or_default();
    let folded = lines
        .iter()
        .filter(|line| !line.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    ContextEntry { first_line, folded }
}

/// The top-level question entries of a document (D-18, Layer B). A non-empty
/// frontmatter `open_questions` list wins, one entry per element. Otherwise, in the
/// section [`derive_open_questions`] reads: a list line at the section's smallest list
/// indent opens an entry; deeper list lines, indented continuations and lazy
/// continuations directly after an entry line fold into it; a horizontal rule, a
/// heading or a non-list line at or below that indent after a blank line closes it and
/// is dropped. A section without any list line yields one entry per `?` line.
pub(super) fn top_level_entries(text: &str, fm: &Mapping) -> Vec<ContextEntry> {
    if let Some(Value::Sequence(items)) = fm.get("open_questions") {
        let entries: Vec<ContextEntry> = items
            .iter()
            .map(|item| {
                let line =
                    sanitize_for_display(&frontmatter::failsafe_str(item).unwrap_or_default());
                ContextEntry {
                    first_line: line.clone(),
                    folded: line,
                }
            })
            .collect();
        if !entries.is_empty() {
            return entries;
        }
    }
    let Some(body) = open_questions_body(text) else {
        return Vec::new();
    };
    let rows: Vec<&str> = body.split('\n').collect();
    let base = rows
        .iter()
        .filter(|row| !is_rule(js_trim(row)))
        .filter_map(|row| list_indent(row))
        .min();
    let clean = |row: &str| sanitize_for_display(js_trim(row));
    let Some(base) = base else {
        return rows
            .iter()
            .map(|row| js_trim(row))
            .filter(|row| row.contains('?') && !is_rule(row) && !is_atx_heading(row))
            .map(|row| entry_of(&[sanitize_for_display(row)]))
            .collect();
    };
    let mut entries = Vec::new();
    let mut open: Option<Vec<String>> = None;
    let mut after_blank = false;
    for row in rows {
        let trimmed = js_trim(row);
        if trimmed.is_empty() {
            after_blank = true;
            continue;
        }
        let blank_before = std::mem::take(&mut after_blank);
        if is_rule(trimmed) || is_atx_heading(trimmed) {
            entries.extend(open.take().map(|lines| entry_of(&lines)));
            continue;
        }
        let indent = row.chars().take_while(|c| c.is_whitespace()).count();
        match list_indent(row) {
            Some(at) if at <= base => {
                entries.extend(open.take().map(|lines| entry_of(&lines)));
                open = Some(vec![clean(row)]);
            }
            Some(_) => {
                if let Some(lines) = open.as_mut() {
                    lines.push(clean(row));
                }
            }
            None if blank_before && indent <= base => {
                entries.extend(open.take().map(|lines| entry_of(&lines)));
            }
            None => {
                if let Some(lines) = open.as_mut() {
                    lines.push(clean(row));
                }
            }
        }
    }
    entries.extend(open.map(|lines| entry_of(&lines)));
    entries
}

/// `deriveOpenQuestionsDigest`: sha256 hex of `<utf-16 length>:<question>` for every
/// question, concatenated.
pub(super) fn questions_digest(questions: &[String]) -> String {
    let mut hasher = Sha256::new();
    for question in questions {
        hasher.update(format!("{}:{}", question.encode_utf16().count(), question));
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Parse the text of one CONTEXT document.
pub(crate) fn parse_context(text: &str) -> ParsedContext {
    let fm = frontmatter::extract(text);
    let questions = derive_open_questions(text, &fm);
    let entries = top_level_entries(text, &fm);
    let status = frontmatter::fm_str(&fm, "status")
        .filter(|status| !status.is_empty())
        .map_or_else(|| "unknown".to_owned(), |status| status.to_lowercase());
    let updated = frontmatter::fm_str(&fm, "updated")
        .filter(|value| !value.is_empty())
        .and_then(|value| frontmatter::moment(&value));
    let acknowledged =
        frontmatter::is_acknowledged(&fm, "questions_digest", &questions_digest(&questions));
    ParsedContext {
        questions,
        entries,
        status,
        updated,
        acknowledged,
    }
}

/// Whether a phase directory entry is a plan artifact: `PLAN.md`, `*-PLAN.md`,
/// `SUMMARY.md` or `*-SUMMARY.md` (presence, not pairing; `*-PLAN-CHECK.md` and the
/// like do not count). D-17.
fn is_plan_artifact(name: &str) -> bool {
    name == "PLAN.md"
        || name == "SUMMARY.md"
        || name.ends_with("-PLAN.md")
        || name.ends_with("-SUMMARY.md")
}

/// Every CONTEXT document with open questions, process-free, sorted by `rel_path`.
pub(super) fn scan_context_questions(
    planning_dir: &Path,
    state: &ProjectState,
) -> Vec<ContextFile> {
    scan_with(&CONTEXT_CACHE, planning_dir, state)
}

/// Every phase directory upstream's `listAuditPhaseTargets` reads: the real
/// subdirectories of each tree's `phases/` (no milestone filter), then every archived
/// phase directory.
fn context_targets(planning_dir: &Path, state: &ProjectState) -> Vec<Target> {
    let mut out = Vec::new();
    for (workstream, _) in state.scopes() {
        let tree = match workstream {
            None => planning_dir.to_path_buf(),
            Some(stream) => planning_dir.join("workstreams").join(&stream.name),
        };
        let phases_dir = tree.join("phases");
        for dir in subdirectories(&phases_dir) {
            out.push(Target {
                path: phases_dir.join(&dir),
                dir,
                scope: Scope::Current,
                workstream: workstream.map(|stream| stream.name.clone()),
            });
        }
    }
    out.extend(archived_targets(planning_dir));
    out
}

fn scan_with(
    cache: &ParseCache<(), ParsedContext>,
    planning_dir: &Path,
    state: &ProjectState,
) -> Vec<ContextFile> {
    let Ok(root_real) = planning_dir.canonicalize() else {
        return Vec::new();
    };
    let project_root = planning_dir.parent().unwrap_or(planning_dir);
    let mut files: Vec<ContextFile> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for target in context_targets(planning_dir, state) {
        let Ok(entries) = std::fs::read_dir(&target.path) else {
            continue;
        };
        // One listing serves both: the CONTEXT names exactly as upstream reads them (no
        // file-type filter, Layer A) and the D-17 flag, which counts regular files only
        // (a directory or symlink named like a plan does not mark the phase planned).
        let mut phase_planned = false;
        let mut listing: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if is_plan_artifact(&name) && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                phase_planned = true;
            }
            listing.push(name);
        }
        let mut names: Vec<String> = listing
            .into_iter()
            .filter(|name| name.contains("-CONTEXT") && name.ends_with(".md"))
            .collect();
        names.sort();
        // The directory's phase through the owning scope's identity (40 D-15); an
        // archived directory of a workstream reads through that workstream too.
        let owner = state
            .scopes()
            .find(|(stream, _)| {
                stream.map(|stream| stream.name.as_str()) == target.workstream.as_deref()
            })
            .map_or(state, |(_, scope)| scope);
        let phase = phase_of_dir(owner, &target.dir);
        let in_current_milestone = match &target.scope {
            Scope::Current => owner.in_current_milestone(&phase),
            Scope::Archived { .. } => false,
        };
        for name in names {
            let path = target.path.join(&name);
            let Some(real) = contained_by_scope(&root_real, &target.scope, &target.path, &path)
            else {
                continue;
            };
            let rel_path = posix_relative(project_root, &path);
            if !seen.insert(rel_path.clone()) {
                continue;
            }
            let mut file = ContextFile {
                rel_path,
                scope: target.scope.clone(),
                workstream: target.workstream.clone(),
                phase: phase.clone(),
                phase_dir: target.dir.clone(),
                in_current_milestone,
                questions: Vec::new(),
                status: "unknown".to_owned(),
                updated: None,
                modified: None,
                acknowledged: false,
                unreadable: None,
                phase_planned,
                entries: Vec::new(),
            };
            match open_checked(&real) {
                Ok(opened) => {
                    file.modified = opened.modified;
                    let parsed = match cache.get(&real, (), opened.key) {
                        Some(hit) => hit,
                        None => match read_text(opened.file) {
                            Ok(text) => {
                                let parsed = Arc::new(parse_context(&text));
                                cache.insert(real, (), opened.key, Arc::clone(&parsed));
                                parsed
                            }
                            Err(reason) => {
                                file.unreadable = Some(reason);
                                files.push(file);
                                continue;
                            }
                        },
                    };
                    if parsed.questions.is_empty() {
                        continue;
                    }
                    file.questions = parsed.questions.clone();
                    file.entries = parsed.entries.clone();
                    file.status = parsed.status.clone();
                    file.updated = parsed.updated;
                    file.acknowledged = parsed.acknowledged;
                }
                Err(reason) => file.unreadable = Some(reason),
            }
            files.push(file);
        }
    }
    files.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_reader::owner_items::evict_project;
    use crate::state_reader::parse_project_state;

    fn questions_of(text: &str) -> Vec<String> {
        parse_context(text).questions
    }

    #[test]
    fn a_none_body_holds_no_questions() {
        assert!(questions_of("## Open Questions\n\nNone\n").is_empty());
        assert!(questions_of("## Open Questions\n\n none \n").is_empty());
        assert!(questions_of("## Open Questions\n\nNONE\n").is_empty());
        assert!(questions_of("## Open Questions\n\n\n").is_empty());
    }

    #[test]
    fn a_none_with_a_period_is_not_the_marker_but_is_no_question_either() {
        assert!(questions_of("## Open Questions\n\nNONE.\n").is_empty());
    }

    #[test]
    fn the_heading_may_carry_a_suffix_and_must_be_level_two() {
        let text = "## Open Questions — all three ANSWERED by research\n\n- Is Y ready?\n";
        assert_eq!(questions_of(text), ["- Is Y ready?"]);
        assert!(questions_of("### Open Questions\n\n- Is Y ready?\n").is_empty());
    }

    #[test]
    fn the_line_filter_keeps_markers_digits_and_question_marks() {
        let text = "## Open Questions\n\n-\n1. Pick X\nWhy now?\nPlain prose.\n*\n* star\n";
        assert_eq!(questions_of(text), ["1. Pick X", "Why now?", "* star"]);
    }

    #[test]
    fn the_section_ends_at_the_next_heading_of_its_level_or_higher() {
        let text = "## Open Questions\n\n- A?\n### Sub\n- B?\n## Next\n- C?\n";
        assert_eq!(questions_of(text), ["- A?", "- B?"]);
    }

    #[test]
    fn the_open_questions_body_is_absent_when_it_asks_nothing() {
        for text in [
            "# T\n\n## Decisions\n\n- a\n",
            "## Open Questions\n\n## Next\n",
            "## Open Questions\n\nNone\n",
        ] {
            assert_eq!(open_questions_body(text), None, "{text:?}");
        }
        let body = open_questions_body("## Open Questions (2)\n\n  - a?\n\n## Next\n").unwrap();
        assert!(body.contains("  - a?"), "untrimmed: {body:?}");
    }

    #[test]
    fn frontmatter_questions_win_and_an_empty_list_falls_back() {
        let text = "---\nopen_questions: [a, b]\n---\n\n## Open Questions\n\n- body?\n";
        assert_eq!(questions_of(text), ["a", "b"]);
        let text = "---\nopen_questions: []\n---\n\n## Open Questions\n\n- body?\n";
        assert_eq!(questions_of(text), ["- body?"]);
    }

    #[test]
    fn invisible_characters_are_stripped() {
        assert_eq!(
            sanitize_for_display("a\u{200b}b\u{ad}c\u{feff}d\u{2028}e"),
            "abcde"
        );
    }

    #[test]
    fn role_tags_and_markers_are_neutralized() {
        assert_eq!(sanitize_for_display("<system>"), "＜system-text＞");
        assert_eq!(sanitize_for_display("</assistant>"), "＜/system-text＞");
        assert_eq!(sanitize_for_display("< USER >"), "＜system-text＞");
        assert_eq!(sanitize_for_display("[INST]"), "[INST-TEXT]");
        assert_eq!(sanitize_for_display("[/system]"), "[/SYSTEM-TEXT]");
        assert_eq!(sanitize_for_display("<<SYS>>"), "«SYS-TEXT»");
        assert_eq!(sanitize_for_display("<</ sys >>"), "«SYS-TEXT»");
    }

    #[test]
    fn protocol_leak_lines_are_dropped() {
        assert_eq!(sanitize_for_display("assistant to=x: y"), "");
        assert_eq!(sanitize_for_display("<|user|>"), "");
        assert_eq!(
            sanitize_for_display("keep\nassistant to=x: y\nkeep too"),
            "keep\nkeep too"
        );
        assert_eq!(
            sanitize_for_display("say assistant to=x: y"),
            "say assistant to=x: y"
        );
    }

    #[test]
    fn the_digest_is_gsd_cores() {
        assert_eq!(
            questions_digest(&["- Is Y ready?".to_owned()]),
            "f9473be7ec4213c58042ed3c06d0725903da6ca8ed79463b5edb6074dfb4775d"
        );
        assert_eq!(
            questions_digest(&[]),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn the_length_prefix_counts_utf16_units() {
        // "- Prüfung ok? 😀" is 15 chars, 16 UTF-16 units, 18 bytes; node prints
        // `crypto.createHash('sha256').update('16:- Prüfung ok? 😀')`.
        let question = "- Prüfung ok? 😀".to_owned();
        assert_eq!(question.encode_utf16().count(), 16);
        assert_eq!(
            questions_digest(&[question]),
            "e84c507007527fe9e3241eebc1794a2ab3611dc6eb7abdce59ccd4356b177e15"
        );
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join(".planning/ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase 1: Alpha** - a\n\n### Phase 1: Alpha\n\n**Goal**: a\n**Depends on**: Nothing\n",
        );
        write(
            &dir.path().join(".planning/STATE.md"),
            "---\nstatus: in_progress\n---\n\n# State\n",
        );
        dir
    }

    const ONE: &str = "## Open Questions\n\n- Is Y ready?\n";

    fn scan_of(root: &Path) -> Vec<ContextFile> {
        let planning = root.join(".planning");
        evict_project(root);
        scan_with(
            &ParseCache::new(64),
            &planning,
            &parse_project_state(&planning),
        )
    }

    fn rels(files: &[ContextFile]) -> Vec<&str> {
        files.iter().map(|f| f.rel_path.as_str()).collect()
    }

    #[test]
    fn an_active_dir_absent_from_the_roadmap_and_any_context_name_are_read() {
        let dir = project();
        write(
            &dir.path().join(".planning/phases/09-gone/09-CONTEXT.md"),
            ONE,
        );
        write(
            &dir.path()
                .join(".planning/phases/01-alpha/NOTES-CONTEXT.md"),
            ONE,
        );
        write(
            &dir.path().join(".planning/phases/01-alpha/01-CONTEXT.txt"),
            ONE,
        );
        write(
            &dir.path().join(".planning/phases/01-alpha/CONTEXT.md"),
            ONE,
        );
        let files = scan_of(dir.path());
        assert_eq!(
            rels(&files),
            [
                ".planning/phases/01-alpha/NOTES-CONTEXT.md",
                ".planning/phases/09-gone/09-CONTEXT.md"
            ]
        );
        assert_eq!(files[1].phase, "09");
        assert!(files.iter().all(|f| f.questions == ["- Is Y ready?"]));
    }

    #[test]
    fn a_file_without_questions_is_omitted_and_an_acknowledged_one_is_flagged() {
        let dir = project();
        write(
            &dir.path().join(".planning/phases/01-alpha/01-CONTEXT.md"),
            "## Open Questions\n\nNone\n",
        );
        let ack = "---\naudit_acknowledged:\n  milestone: v1\n  at: 2026-01-01\n  questions_digest: f9473be7ec4213c58042ed3c06d0725903da6ca8ed79463b5edb6074dfb4775d\n---\n\n## Open Questions\n\n- Is Y ready?\n";
        write(
            &dir.path().join(".planning/phases/01-alpha/02-CONTEXT.md"),
            ack,
        );
        let files = scan_of(dir.path());
        assert_eq!(rels(&files), [".planning/phases/01-alpha/02-CONTEXT.md"]);
        assert!(files[0].acknowledged);
    }

    #[cfg(unix)]
    #[test]
    fn a_context_link_may_stay_in_the_planning_tree_only_and_an_archived_one_in_its_phase() {
        let dir = project();
        let planning = dir.path().join(".planning");
        write(&dir.path().join("outside/00-CONTEXT.md"), ONE);
        write(&planning.join("shared/notes.md"), ONE);
        for (phase, target, read) in [
            (
                "phases/01-alpha",
                dir.path().join("outside/00-CONTEXT.md"),
                false,
            ),
            ("phases/01-alpha", planning.join("shared/notes.md"), true),
            (
                "milestones/v0.9-phases/01-old",
                planning.join("shared/notes.md"),
                false,
            ),
        ] {
            let phase_dir = planning.join(phase);
            std::fs::create_dir_all(&phase_dir).unwrap();
            let link = phase_dir.join("01-CONTEXT.md");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                scan_of(dir.path()).len(),
                usize::from(read),
                "{phase} {target:?}"
            );
            std::fs::remove_file(&link).unwrap();
        }
    }

    #[test]
    fn the_questions_of_an_unfinished_discussion_are_read() {
        let dir = project();
        let draft = ".planning/phases/01-alpha/01-CONTEXT-DRAFT.md";
        write(&dir.path().join(draft), ONE);
        assert_eq!(rels(&scan_of(dir.path())), [draft]);
    }

    #[test]
    fn archived_and_workstream_directories_are_read_with_their_scope() {
        let dir = project();
        write(
            &dir.path()
                .join(".planning/milestones/v0.9-phases/00-legacy/00-CONTEXT.md"),
            ONE,
        );
        write(
            &dir.path().join(".planning/workstreams/ws1/ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase 1: Stream** - s\n\n### Phase 1: Stream\n\n**Goal**: s\n",
        );
        write(
            &dir.path().join(".planning/workstreams/ws1/STATE.md"),
            "---\nstatus: in_progress\n---\n",
        );
        write(
            &dir.path()
                .join(".planning/workstreams/ws1/phases/01-stream/01-CONTEXT.md"),
            ONE,
        );
        let files = scan_of(dir.path());
        assert_eq!(files.len(), 2);
        let archived = files.iter().find(|f| f.phase == "00").unwrap();
        assert!(matches!(&archived.scope, Scope::Archived { label, .. } if label == "v0.9"));
        assert!(!archived.in_current_milestone);
        let stream = files.iter().find(|f| f.phase == "01").unwrap();
        assert_eq!(stream.workstream.as_deref(), Some("ws1"));
        assert!(stream.in_current_milestone);
    }

    fn entries_of(text: &str) -> Vec<String> {
        parse_context(text)
            .entries
            .into_iter()
            .map(|entry| entry.folded)
            .collect()
    }

    #[test]
    fn wrapped_and_nested_lines_fold_into_their_entry() {
        let text = "## Open Questions\n\n- a?\n  wrapped\n- b?\n  - sub\n    deeper\n- c?\n";
        assert_eq!(
            entries_of(text),
            ["- a? wrapped", "- b? - sub deeper", "- c?"]
        );
    }

    #[test]
    fn a_numbered_list_with_continuations_gives_one_entry_each() {
        let text =
            "## Open questions (carry on)\n\n1. one?\n   more\n2. two?\n3) three?\n   tail\n";
        assert_eq!(
            entries_of(text),
            ["1. one? more", "2. two?", "3) three? tail"]
        );
    }

    #[test]
    fn an_intro_a_rule_and_a_heading_never_count() {
        let text = "## Open Questions\n\n**Intro paragraph.**\n\n- a?\n  wrapped\n\n---\n\n- b?\n### Notes?\ntrailing prose\n";
        assert_eq!(entries_of(text), ["- a? wrapped", "- b?"]);
    }

    #[test]
    fn a_lazy_continuation_folds_but_a_non_list_line_after_a_blank_does_not() {
        let text = "## Open Questions\n\n- a?\nlazy\n\nprose after a blank\n- b?\n";
        assert_eq!(entries_of(text), ["- a? lazy", "- b?"]);
        let text = "## Open Questions\n\n- a?\n\n  indented after a blank\n";
        assert_eq!(entries_of(text), ["- a? indented after a blank"]);
    }

    #[test]
    fn a_section_without_list_lines_counts_its_question_lines() {
        let text = "## Open Questions\n\nWhy now?\nPlain prose.\n---\nWho decides?\n";
        assert_eq!(entries_of(text), ["Why now?", "Who decides?"]);
    }

    #[test]
    fn frontmatter_questions_give_one_entry_per_element() {
        let text = "---\nopen_questions: [a, b]\n---\n\n## Open Questions\n\n- body?\n";
        assert_eq!(entries_of(text), ["a", "b"]);
    }

    #[test]
    fn a_none_section_has_no_entries_and_layer_a_is_untouched() {
        assert!(entries_of("## Open Questions\n\nNone\n").is_empty());
        let text = "## Open Questions\n\n- a?\n  wrapped\n- b?\n";
        assert_eq!(questions_of(text), ["- a?", "- b?"]);
    }

    #[test]
    fn the_live_shapes_count_their_entries() {
        let tagged = "<open_questions>\n## Open Questions\n\n**Intro.**\n\n- **OQ-01 — A.** text?\n  more\n- **OQ-02 — B.** text?\n  - **GD-1** nested\n- **OQ-03 — C.** text\n\n</open_questions>\n\n## Decisions\n";
        assert_eq!(entries_of(tagged).len(), 3);
        let numbered = "## Open questions (do not resolve here — carry on)\n\n1. **A?** text\n   cont\n2. **B?** text\n3. **C?** text\n";
        assert_eq!(entries_of(numbered).len(), 3);
    }

    #[test]
    fn hostile_entry_text_is_sanitized_and_a_huge_section_is_linear() {
        let text = "## Open Questions\n\n- a\u{200b}?\n  <system>x</system>\n";
        let entry = &parse_context(text).entries[0];
        assert_eq!(entry.first_line, "- a?");
        assert!(!entry.folded.contains("<system>"), "{}", entry.folded);
        let mut big = String::from("## Open Questions\n\n");
        for at in 0..10_000 {
            big.push_str(&format!("- q{at}?\n  cont\n"));
        }
        assert_eq!(parse_context(&big).entries.len(), 10_000);
    }

    #[test]
    fn plan_artifacts_are_plans_and_summaries_only() {
        for name in ["PLAN.md", "02-01-PLAN.md", "SUMMARY.md", "02-01-SUMMARY.md"] {
            assert!(is_plan_artifact(name), "{name}");
        }
        for name in [
            "02-01-PLAN-CHECK.md",
            "02-01-PLAN-REVIEW.md",
            "02-REVIEW.md",
            "02-CONTEXT.md",
            "PLAN.txt",
            "NOPLAN.md.bak",
        ] {
            assert!(!is_plan_artifact(name), "{name}");
        }
    }

    #[test]
    fn the_scan_flags_a_phase_with_a_plan_or_summary_file() {
        let planned_with = |extra: &str| {
            let dir = project();
            let phase = dir.path().join(".planning/phases/01-alpha");
            write(&phase.join("01-CONTEXT.md"), ONE);
            if !extra.is_empty() {
                write(&phase.join(extra), "x\n");
            }
            let files = scan_of(dir.path());
            assert_eq!(files.len(), 1, "{extra}");
            files[0].phase_planned
        };
        assert!(planned_with("01-01-PLAN.md"));
        assert!(planned_with("01-01-SUMMARY.md"));
        assert!(planned_with("PLAN.md"));
        assert!(planned_with("SUMMARY.md"));
        assert!(!planned_with(""));
        assert!(!planned_with("01-01-PLAN-CHECK.md"));
        assert!(!planned_with("01-REVIEW.md"));
    }

    #[test]
    fn a_directory_named_like_a_plan_does_not_mark_the_phase_planned() {
        let dir = project();
        let phase = dir.path().join(".planning/phases/01-alpha");
        write(&phase.join("01-CONTEXT.md"), ONE);
        std::fs::create_dir_all(phase.join("01-01-PLAN.md")).unwrap();
        let files = scan_of(dir.path());
        assert!(!files[0].phase_planned);
    }

    #[test]
    fn a_second_scan_reads_nothing_from_disk() {
        let dir = project();
        write(
            &dir.path().join(".planning/phases/01-alpha/01-CONTEXT.md"),
            ONE,
        );
        let planning = dir.path().join(".planning");
        let state = parse_project_state(&planning);
        let cache = ParseCache::new(64);
        let before = crate::state_reader::owner_items::CACHE_HITS.with(std::cell::Cell::get);
        let first = scan_with(&cache, &planning, &state);
        let second = scan_with(&cache, &planning, &state);
        let after = crate::state_reader::owner_items::CACHE_HITS.with(std::cell::Cell::get);
        assert_eq!(first, second);
        assert_eq!(after - before, 1);
    }

    #[test]
    fn a_context_file_attributes_to_its_directory_s_declared_phase() {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        write(
            &planning.join("config.json"),
            r#"{"phase_naming":"custom","project_code":"CCM"}"#,
        );
        write(
            &planning.join("ROADMAP.md"),
            "# Roadmap\n\n## Phases\n\n- [ ] **Phase AUTH: Login** - a\n\n### Phase AUTH: Login\n\n**Goal**: a\n",
        );
        write(
            &planning.join("STATE.md"),
            "---\nstatus: in_progress\n---\n",
        );
        write(&planning.join("phases/CCM-AUTH-login/AUTH-CONTEXT.md"), ONE);
        let files = scan_of(dir.path());
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].phase, "AUTH");
        assert!(files[0].in_current_milestone);
    }
}
