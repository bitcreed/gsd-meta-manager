use std::path::{Path, PathBuf};

use super::disk_status::read_document;
use super::driver_frontmatter::read_run_file_capped;
use super::roadmap_md::{atx_heading, fenced_line_mask, phase_section_title};
use crate::text::Untrusted;

/// One `999.*` directory under `.planning/phases/`. Text fields are [`Untrusted`]: they come from a
/// cloned repository, and the type (no `Display`, no `AsRef<str>`) keeps them out of ratatui sinks.
#[derive(Debug, Clone)]
pub struct BacklogItem {
    pub dir_name: Untrusted,
    pub number: Untrusted,
    pub description: Untrusted,
    pub content: Option<Untrusted>,
    /// Path to the first .md file in the backlog item directory.
    pub path: Option<PathBuf>,
}

/// `(number, slug)` from e.g. "999.3-queue-editor"; names with `{` or newlines (broken JSON output)
/// are rejected.
pub fn parse_backlog_dir_name(name: &str) -> Option<(String, String)> {
    if name.contains('{') || name.contains('\n') {
        return None;
    }
    let rest = name.strip_prefix("999.")?;
    let dash_pos = rest.find('-')?;
    let number = format!("999.{}", &rest[..dash_pos]);
    let slug = rest[dash_pos + 1..].to_string();
    Some((number, slug))
}

/// The one rule for both the overview count and the Backlog tab. One `read_dir`, no file reads: it
/// runs on every dashboard refresh.
pub fn backlog_dirs(planning_dir: &Path) -> Vec<(String, String, String)> {
    let phases_dir = planning_dir.join("phases");
    let entries = match std::fs::read_dir(&phases_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    entries
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|n| n.starts_with("999"))
                .unwrap_or(false)
                && e.file_type().map(|t| t.is_dir()).unwrap_or(false)
        })
        .filter_map(|e| {
            let dir_name = e.file_name().to_string_lossy().to_string();
            let (number, slug) = parse_backlog_dir_name(&dir_name)?;
            Some((dir_name, number, slug))
        })
        .collect()
}

pub fn count_backlog_dirs(planning_dir: &Path) -> usize {
    backlog_dirs(planning_dir).len()
}

/// Leaves `content` unset. Description: the ROADMAP.md title without `(BACKLOG)` (other markers
/// stay), else the first `#` heading of the first `.md`, else the humanized slug.
pub fn parse_backlog_items(planning_dir: &Path) -> Vec<BacklogItem> {
    let phases_dir = planning_dir.join("phases");
    let roadmap = read_document(planning_dir.join("ROADMAP.md")).unwrap_or_default();

    let mut items: Vec<BacklogItem> = backlog_dirs(planning_dir)
        .into_iter()
        .map(|(dir_name, number, slug)| {
            let item_dir = phases_dir.join(&dir_name);

            // An item is its directory name; a `.md` body is optional and usually absent.
            let md_path = find_first_md_file(&item_dir);

            let description = roadmap_title(&roadmap, &number)
                .or_else(|| first_heading(&read_item_file(md_path.as_deref()?)?))
                .unwrap_or_else(|| humanize_slug(&slug));

            // The one place these fields are wrapped as untrusted.
            BacklogItem {
                dir_name: Untrusted::from_untrusted_source(dir_name),
                number: Untrusted::from_untrusted_source(number),
                description: Untrusted::from_untrusted_source(description),
                content: None,
                path: md_path,
            }
        })
        .collect();

    items.sort_by(|a, b| {
        // A sort key is compared, never shown, so raw bytes are right.
        backlog_number_ordering(
            a.number.as_raw_for_logic_only(),
            b.number.as_raw_for_logic_only(),
        )
    });

    items
}

/// The number is a third party's directory name: `999.NaN` parses as f64, so non-finite values get
/// the same default as a failed parse.
fn backlog_sort_key(number: &str) -> f64 {
    number
        .strip_prefix("999.")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .unwrap_or(0.0)
}

/// Total order: `total_cmp` on the key, then the number text, so tied keys (`999.x`, `999.NaN`)
/// don't keep `read_dir` order.
fn backlog_number_ordering(a: &str, b: &str) -> std::cmp::Ordering {
    backlog_sort_key(a)
        .total_cmp(&backlog_sort_key(b))
        .then_with(|| a.cmp(b))
}

/// The item's ROADMAP.md section (GSD's backlog capture writes only there, leaving `.gitkeep` in
/// the directory), then its `.md` files in name order. `None` when neither. Raw, untrusted text.
pub fn load_backlog_content(planning_dir: &Path, dir_name: &str) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();

    let roadmap_entry = parse_backlog_dir_name(dir_name).and_then(|(number, _)| {
        let roadmap = read_document(planning_dir.join("ROADMAP.md")).ok()?;
        super::roadmap_md::phase_section(&roadmap, &number)
    });
    parts.extend(roadmap_entry);

    parts.extend(dir_md_parts(planning_dir, dir_name));

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

/// Labelled `── <file name> ──`, shared by [`load_backlog_content`] and [`backlog_dispatch_entry`].
fn dir_md_parts(planning_dir: &Path, dir_name: &str) -> Vec<String> {
    let item_dir = planning_dir.join("phases").join(dir_name);
    md_files(&item_dir)
        .into_iter()
        .filter_map(|md_path| {
            let body = read_item_file(&md_path)?;
            let name = md_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Some(format!("── {name} ──\n\n{}", body.trim_end()))
        })
        .collect()
}

/// Dispatch text: the item's ROADMAP.md section only, else its `.md` files. PROMOTED items are not
/// special-cased. Raw text from a cloned repository: the caller cleans and bounds it.
pub fn backlog_dispatch_entry(planning_dir: &Path, dir_name: &str) -> Option<String> {
    let section = parse_backlog_dir_name(dir_name).and_then(|(number, _)| {
        let roadmap = read_document(planning_dir.join("ROADMAP.md")).ok()?;
        super::roadmap_md::phase_section(&roadmap, &number)
    });
    if section.is_some() {
        return section;
    }
    let parts = dir_md_parts(planning_dir, dir_name);
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

/// File and 1-based line the edit key opens: the item's ROADMAP.md heading (preferred even when a
/// directory `.md` exists), else `md_path` at the top.
pub fn backlog_edit_target(
    planning_dir: &Path,
    dir_name: &str,
    md_path: Option<&Path>,
) -> Option<(PathBuf, Option<usize>)> {
    let roadmap_path = planning_dir.join("ROADMAP.md");
    let roadmap_line = parse_backlog_dir_name(dir_name).and_then(|(number, _)| {
        let roadmap = read_document(&roadmap_path).ok()?;
        super::roadmap_md::phase_section_line(&roadmap, &number)
    });
    match roadmap_line {
        Some(line) => Some((roadmap_path, Some(line))),
        None => md_path.map(|p| (p.to_path_buf(), None)),
    }
}

/// Without the `(BACKLOG)` marker.
fn roadmap_title(roadmap: &str, number: &str) -> Option<String> {
    let title = phase_section_title(roadmap, number)?;
    let title = title.strip_suffix("(BACKLOG)").unwrap_or(&title).trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// Skips frontmatter and fenced code, where a `#` line is a comment.
fn first_heading(text: &str) -> Option<String> {
    let mut lines: Vec<&str> = text.lines().collect();
    let is_marker = |line: &&str| line.trim_end() == "---";
    if lines.first().is_some_and(is_marker) {
        if let Some(end) = lines.iter().skip(1).position(is_marker) {
            lines.drain(..end + 2);
        }
    }
    let fenced = fenced_line_mask(&lines);
    lines
        .iter()
        .zip(fenced)
        .filter(|(_, fenced)| !fenced)
        .filter_map(|(line, _)| atx_heading(line))
        .find(|(level, title)| *level == 1 && !title.is_empty())
        .map(|(_, title)| title)
}

/// `None` if unreadable, non-UTF-8 or over 1 MiB. Links are not followed, so a file swapped in
/// after the listing is refused too.
fn read_item_file(path: &Path) -> Option<String> {
    String::from_utf8(read_run_file_capped(path).ok()?).ok()
}

fn find_first_md_file(dir: &Path) -> Option<std::path::PathBuf> {
    md_files(dir).into_iter().next()
}

/// Regular files only, sorted: a link could put a file from elsewhere into the content pane and a
/// dispatched prompt.
fn md_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = read
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|ext| ext == "md").unwrap_or(false))
        .filter(|e| e.file_type().is_ok_and(|kind| kind.is_file()))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    entries.into_iter().map(|e| e.path()).collect()
}

fn humanize_slug(slug: &str) -> String {
    let mut s = slug.replace('-', " ");
    if let Some(first) = s.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_backlog_dir_name_valid() {
        let result = parse_backlog_dir_name("999.3-queue-editor-and-reorder");
        assert_eq!(
            result,
            Some(("999.3".to_string(), "queue-editor-and-reorder".to_string()))
        );
    }

    #[test]
    fn test_parse_backlog_dir_name_with_brace() {
        assert_eq!(
            parse_backlog_dir_name("999.1-{\n  \"slug\": \"test\"\n}"),
            None
        );
    }

    #[test]
    fn test_parse_backlog_dir_name_no_prefix() {
        assert_eq!(parse_backlog_dir_name("05-state-reader"), None);
    }

    #[test]
    fn test_humanize_slug() {
        assert_eq!(
            humanize_slug("queue-editor-and-reorder"),
            "Queue editor and reorder"
        );
    }

    fn sorted_from(names: &[&'static str], rotate: usize) -> Vec<&'static str> {
        let mut values: Vec<&'static str> = names.to_vec();
        values.rotate_left(rotate % names.len().max(1));
        values.sort_by(|a, b| backlog_number_ordering(a, b));
        values
    }

    /// Formatted as strings because `NaN != NaN`.
    fn sorted_keys_from(names: &[&'static str], rotate: usize) -> Vec<String> {
        sorted_from(names, rotate)
            .iter()
            .map(|name| format!("{:?}", backlog_sort_key(name)))
            .collect()
    }

    /// A cloned repository can name a directory `999.NaN-x`, and `"NaN"` parses as an `f64`.
    #[test]
    fn a_non_numeric_suffix_cannot_make_the_order_depend_on_the_input_permutation() {
        // One non-numeric entry, so all keys are distinct.
        let distinct = ["999.1", "999.NaN", "999.2", "999.3", "999.10", "999.4"];
        let reference = sorted_from(&distinct, 0);
        for rotate in 1..distinct.len() {
            assert_eq!(
                sorted_from(&distinct, rotate),
                reference,
                "sorting the same set from rotation {rotate} produced {:?}, but \
                 from rotation 0 it produced {reference:?}. A comparator whose \
                 answer depends on the input permutation is not a total order, \
                 and the Backlog tab's order is then a function of whatever \
                 `read_dir` happened to return first.",
                sorted_from(&distinct, rotate)
            );
        }
        assert_eq!(
            reference,
            vec!["999.NaN", "999.1", "999.2", "999.3", "999.4", "999.10"],
            "a non-finite suffix must sort as its documented fallback key, \
             deterministically, rather than wherever the sort's internal state \
             leaves it"
        );

        // Tied keys: only the key sequence is asserted here, so a key-order regression and a
        // removed tiebreak fail in different tests.
        let with_ties = [
            "999.1", "999.NaN", "999.2", "999.3", "999.NaN", "999.10", "999.nan", "999.4",
        ];
        let reference_keys = sorted_keys_from(&with_ties, 0);
        for rotate in 1..with_ties.len() {
            assert_eq!(
                sorted_keys_from(&with_ties, rotate),
                reference_keys,
                "the sorted sequence of KEYS changed with the input permutation \
                 (rotation {rotate}), which no total order permits"
            );
        }
        assert_eq!(
            reference_keys,
            vec!["0.0", "0.0", "0.0", "1.0", "2.0", "3.0", "4.0", "10.0"],
            "every non-finite suffix takes the fallback key and the finite ones \
             ascend; a `NaN` surviving into this list would mean the finite \
             filter stopped filtering"
        );
    }

    /// `sort_by` is stable, so without a tiebreak tied entries keep `read_dir`'s order.
    #[test]
    fn tied_keys_are_ordered_by_the_element_so_read_dir_cannot_decide_the_display_order() {
        // Both take the fallback key; alphabetical order is the reverse of input order.
        let tied = ["999.zebra", "999.alpha"];
        assert_eq!(
            backlog_sort_key(tied[0]),
            backlog_sort_key(tied[1]),
            "the fixture is only meaningful if the two keys actually TIE; if \
             these ever differ, this control is exercising the numeric path \
             and proves nothing about tied elements"
        );

        let reference = sorted_from(&tied, 0);
        for rotate in 1..tied.len() {
            assert_eq!(
                sorted_from(&tied, rotate),
                reference,
                "two items whose keys tie came out in a different ELEMENT order \
                 from rotation {rotate} than from rotation 0 ({:?} vs \
                 {reference:?}). The key sequence being permutation-independent \
                 is not enough: the operator reads elements, and a tied group \
                 that inherits `read_dir`'s order is the filesystem deciding \
                 the display order.",
                sorted_from(&tied, rotate)
            );
        }
        assert_eq!(
            reference,
            vec!["999.alpha", "999.zebra"],
            "tied keys must fall back to comparing the elements themselves, so \
             the order is total over elements and reproducible"
        );
    }

    /// Antisymmetry and transitivity over every pair and triple, hostile input included.
    #[test]
    fn the_backlog_comparator_is_antisymmetric_and_transitive_including_over_a_nan_suffix() {
        use std::cmp::Ordering;
        let names = [
            "999.1", "999.NaN", "999.2", "999.10", "999.nan", "999.x", "999.inf", "999.0",
        ];

        for a in names {
            assert_eq!(
                backlog_number_ordering(a, a),
                Ordering::Equal,
                "{a:?} must compare equal to itself"
            );
            for b in names {
                assert_eq!(
                    backlog_number_ordering(a, b),
                    backlog_number_ordering(b, a).reverse(),
                    "antisymmetry failed for ({a:?}, {b:?})"
                );
            }
        }

        for a in names {
            for b in names {
                for c in names {
                    let (ab, bc, ac) = (
                        backlog_number_ordering(a, b),
                        backlog_number_ordering(b, c),
                        backlog_number_ordering(a, c),
                    );
                    if ab == Ordering::Less && bc == Ordering::Less {
                        assert_eq!(
                            ac,
                            Ordering::Less,
                            "transitivity failed: {a:?} < {b:?} < {c:?} but \
                             {a:?} vs {c:?} is {ac:?}"
                        );
                    }
                    if ab == Ordering::Equal && bc == Ordering::Equal {
                        assert_eq!(
                            ac,
                            Ordering::Equal,
                            "transitivity of equality failed: {a:?} == {b:?} == \
                             {c:?} but {a:?} vs {c:?} is {ac:?}. This is the \
                             exact shape the pre-fix comparator had — `NaN` \
                             compared Equal to everything while the finite keys \
                             around it did not compare equal to each other."
                        );
                    }
                }
            }
        }
    }

    /// Guards the order of ordinary items, which the hostile-input tests cannot see.
    #[test]
    fn well_formed_backlog_numbers_keep_the_order_they_had_before_the_total_order_fix() {
        let names = ["999.10", "999.2", "999.1", "999.3", "999.21"];
        assert_eq!(
            sorted_from(&names, 0),
            vec!["999.1", "999.2", "999.3", "999.10", "999.21"],
            "well-formed items are ordered by their numeric value, exactly as \
             they were before the comparator changed"
        );
        for rotate in 1..names.len() {
            assert_eq!(sorted_from(&names, rotate), sorted_from(&names, 0));
        }
    }

    #[test]
    fn a_non_finite_or_unparsable_suffix_takes_the_same_fallback_key() {
        for unusable in ["999.NaN", "999.nan", "999.inf", "999.-inf", "999.x", "999."] {
            assert_eq!(
                backlog_sort_key(unusable),
                0.0,
                "{unusable:?} cannot name a position on the number line, so it \
                 must take the same fallback as a suffix that does not parse at \
                 all — two unrepresentable cases, one answer"
            );
        }
        assert_eq!(backlog_sort_key("999.7"), 7.0);
        assert_eq!(backlog_sort_key("999.10"), 10.0);
    }

    /// Sanitized, real-shaped roadmap: ordinary phase, Progress table, `## Backlog` with a
    /// non-`(BACKLOG)` suffix and blockquote, `---` footer.
    const FIXTURE_ROADMAP: &str = "\
# Roadmap: sample

## Phases

- [x] **Phase 1: Foundation** - base

### Phase 1: Foundation

**Goal:** Build the base.

## Progress

| Phase | Plans Complete | Status | Completed |
|-------|----------------|--------|-----------|
| 1. Foundation | 1/1 | Complete | 2026-01-01 |

## Backlog

### Phase 999.1: Alternate transport fallback (BACKLOG)

**Goal:** [Captured for future planning] Read the device another way when the
primary transport is unavailable.
**Requirements:** REQ-05, REQ-06
**Plans:** 0 plans

**Why deferred:** measure the primary path first.

- **Slower.** The fallback reads at a fraction of the primary rate.

Plans:

- [ ] TBD (promote with /gsd-review-backlog when ready)

### Phase 999.2: Desktop notification with live progress (PROMOTED AND DELIVERED)

> **DELIVERED by a quick task.** Kept as the capture that was acted on.

**Goal:** [Captured for future planning] Show one notification that updates in place.
**Requirements:** TBD
**Plans:** 0 plans

---
*Roadmap created: 2026-01-01*
*Phase 999.2 added: 2026-01-02*
";

    /// `999.x` directories holding only `.gitkeep`, content in ROADMAP.md. Hold the `TempDir`.
    fn backlog_fixture() -> (tempfile::TempDir, std::path::PathBuf) {
        let td = tempfile::TempDir::new().expect("temp dir");
        let planning = td.path().join(".planning");
        for dir in [
            "999.1-alternate-transport-fallback",
            "999.2-desktop-notification-live-progress",
        ] {
            let item = planning.join("phases").join(dir);
            std::fs::create_dir_all(&item).unwrap();
            std::fs::write(item.join(".gitkeep"), "").unwrap();
        }
        std::fs::write(planning.join("ROADMAP.md"), FIXTURE_ROADMAP).unwrap();
        (td, planning)
    }

    /// ROADMAP.md wins even when a directory `.md` also exists.
    #[test]
    fn the_edit_target_is_the_roadmap_section_line_when_one_exists() {
        let (_td, planning) = backlog_fixture();
        let dir = "999.2-desktop-notification-live-progress";
        let dir_md = planning.join("phases").join(dir).join("999.2-CONTEXT.md");
        std::fs::write(&dir_md, "# Context\n").unwrap();

        let (path, line) = backlog_edit_target(&planning, dir, Some(&dir_md))
            .expect("the item has a ROADMAP.md section");
        assert_eq!(path, planning.join("ROADMAP.md"));
        let line = line.expect("a heading line");
        assert!(
            FIXTURE_ROADMAP
                .lines()
                .nth(line - 1)
                .is_some_and(|l| l.starts_with("### Phase 999.2")),
            "line {line} is not the 999.2 heading"
        );
    }

    /// No ROADMAP.md entry: the directory `.md` at the top; neither: `None`.
    #[test]
    fn the_edit_target_falls_back_to_the_dir_md_then_to_none() {
        let (_td, planning) = backlog_fixture();
        std::fs::write(planning.join("ROADMAP.md"), "# Roadmap\n").unwrap();
        let dir = "999.1-alternate-transport-fallback";
        let dir_md = planning.join("phases").join(dir).join("999.1-CONTEXT.md");

        assert_eq!(
            backlog_edit_target(&planning, dir, Some(&dir_md)),
            Some((dir_md.clone(), None))
        );
        assert_eq!(backlog_edit_target(&planning, dir, None), None);
    }

    #[test]
    fn a_gitkeep_only_backlog_item_loads_its_roadmap_section() {
        let (_td, planning) = backlog_fixture();

        let content = load_backlog_content(&planning, "999.1-alternate-transport-fallback")
            .expect("the item's ROADMAP.md section is its content");

        assert!(
            content.starts_with("### Phase 999.1: Alternate transport fallback (BACKLOG)"),
            "the section opens with its own heading: {content:?}"
        );
        for body in [
            "**Goal:** [Captured for future planning] Read the device another way",
            "**Requirements:** REQ-05, REQ-06",
            "**Why deferred:** measure the primary path first.",
            "- [ ] TBD (promote with /gsd-review-backlog when ready)",
        ] {
            assert!(content.contains(body), "missing {body:?} in {content:?}");
        }
        assert!(
            !content.contains("Phase 999.2") && !content.contains("## Backlog"),
            "the section ends at the next heading: {content:?}"
        );
    }

    /// A delivered item has another heading marker; the last entry stops at the thematic break.
    #[test]
    fn the_last_backlog_section_stops_before_the_document_footer() {
        let (_td, planning) = backlog_fixture();

        let content = load_backlog_content(&planning, "999.2-desktop-notification-live-progress")
            .expect("a PROMOTED-AND-DELIVERED item still has its section");

        assert!(content.contains("(PROMOTED AND DELIVERED)"), "{content:?}");
        assert!(
            content.contains("> **DELIVERED by a quick task.**"),
            "{content:?}"
        );
        assert!(content.contains("**Plans:** 0 plans"), "{content:?}");
        assert!(
            !content.contains("Roadmap created") && !content.contains("---"),
            "the footer after the thematic break is not part of the item: {content:?}"
        );
    }

    /// Directory files follow the ROADMAP section, labelled, in name order.
    #[test]
    fn md_files_in_the_backlog_dir_follow_the_roadmap_section_in_name_order() {
        let (_td, planning) = backlog_fixture();
        let item = planning.join("phases/999.1-alternate-transport-fallback");
        std::fs::write(
            item.join("999.1-RESEARCH.md"),
            "# Research\n\nMeasured rates.\n",
        )
        .unwrap();
        std::fs::write(
            item.join("999.1-CONTEXT.md"),
            "# Context\n\nDecisions so far.\n",
        )
        .unwrap();

        let content = load_backlog_content(&planning, "999.1-alternate-transport-fallback")
            .expect("section plus files");

        let at = |needle: &str| {
            content
                .find(needle)
                .unwrap_or_else(|| panic!("missing {needle:?} in {content:?}"))
        };
        assert!(at("### Phase 999.1:") < at("999.1-CONTEXT.md"));
        assert!(at("999.1-CONTEXT.md") < at("Decisions so far."));
        assert!(at("Decisions so far.") < at("999.1-RESEARCH.md"));
        assert!(at("999.1-RESEARCH.md") < at("Measured rates."));
        assert!(!content.contains(".gitkeep"), "only .md files are content");
    }

    #[test]
    fn md_files_alone_load_when_the_roadmap_has_no_entry() {
        let (_td, planning) = backlog_fixture();
        std::fs::remove_file(planning.join("ROADMAP.md")).unwrap();
        let item = planning.join("phases/999.1-alternate-transport-fallback");
        std::fs::write(
            item.join("999.1-BACKLOG.md"),
            "# Queue editor\n\nMake it reorderable.\n",
        )
        .unwrap();

        let content = load_backlog_content(&planning, "999.1-alternate-transport-fallback")
            .expect("the .md file is content on its own");
        assert!(content.contains("Make it reorderable."), "{content:?}");
        assert!(content.contains("999.1-BACKLOG.md"), "{content:?}");
    }

    /// No entry and no `.md` (e.g. left after promotion): the pane's empty state.
    #[test]
    fn an_item_with_neither_a_roadmap_entry_nor_md_files_is_empty() {
        let (_td, planning) = backlog_fixture();
        let orphan = planning.join("phases/999.3-left-behind-after-promotion");
        std::fs::create_dir_all(&orphan).unwrap();
        std::fs::write(orphan.join(".gitkeep"), "").unwrap();

        assert_eq!(
            load_backlog_content(&planning, "999.3-left-behind-after-promotion"),
            None
        );
    }

    /// `999.1` must not take `999.10`'s section or vice versa, whichever comes first.
    #[test]
    fn a_backlog_number_matches_its_own_section_not_a_numeric_neighbour() {
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        for dir in ["999.1-one", "999.10-ten"] {
            std::fs::create_dir_all(planning.join("phases").join(dir)).unwrap();
        }
        std::fs::write(
            planning.join("ROADMAP.md"),
            "## Backlog\n\n### Phase 999.10: Ten (BACKLOG)\n\nTEN BODY\n\n\
             ### Phase 999.1: One (BACKLOG)\n\nONE BODY\n",
        )
        .unwrap();

        let one = load_backlog_content(&planning, "999.1-one").expect("999.1 has a section");
        assert!(
            one.contains("ONE BODY") && !one.contains("TEN BODY"),
            "{one:?}"
        );
        let ten = load_backlog_content(&planning, "999.10-ten").expect("999.10 has a section");
        assert!(
            ten.contains("TEN BODY") && !ten.contains("ONE BODY"),
            "{ten:?}"
        );
    }

    /// The section stops at the next `### Phase`, `## ` heading or thematic break, keeps `####`,
    /// and never takes a longer number's.
    #[test]
    fn the_dispatch_entry_is_the_roadmap_section_and_only_that() {
        let (_td, planning) = backlog_fixture();
        std::fs::create_dir_all(planning.join("phases/999.10-ten")).unwrap();
        std::fs::write(
            planning.join("ROADMAP.md"),
            "## Backlog\n\n### Phase 999.1: One (BACKLOG)\n\nONE BODY\n\n#### Sub\n\nSUB BODY\n\n\
             ### Phase 999.10: Ten (BACKLOG)\n\nTEN BODY\n\n---\n\nAFTER BREAK\n\n\
             ## Next milestone\n\nOUTSIDE\n",
        )
        .unwrap();
        let one = backlog_dispatch_entry(&planning, "999.1-alternate-transport-fallback").unwrap();
        assert!(one.starts_with("### Phase 999.1:"), "{one:?}");
        assert!(one.contains("ONE BODY") && one.contains("#### Sub") && one.contains("SUB BODY"));
        assert!(!one.contains("TEN BODY"), "{one:?}");
        let ten = backlog_dispatch_entry(&planning, "999.10-ten").unwrap();
        assert!(
            ten.contains("TEN BODY") && !ten.contains("ONE BODY"),
            "{ten:?}"
        );
        assert!(
            !ten.contains("AFTER BREAK") && !ten.contains("OUTSIDE"),
            "{ten:?}"
        );
    }

    #[test]
    fn the_dispatch_entry_falls_back_to_the_labelled_dir_md_then_to_none() {
        let (_td, planning) = backlog_fixture();
        let dir = "999.1-alternate-transport-fallback";
        std::fs::write(planning.join("ROADMAP.md"), "## Backlog\n").unwrap();
        assert_eq!(backlog_dispatch_entry(&planning, dir), None);
        std::fs::write(
            planning.join("phases").join(dir).join("999.1-NOTE.md"),
            "# Note\n\nDo it this way.\n",
        )
        .unwrap();
        let entry = backlog_dispatch_entry(&planning, dir).unwrap();
        assert!(
            entry.starts_with("── 999.1-NOTE.md ──\n\n# Note"),
            "{entry:?}"
        );
        assert!(entry.contains("Do it this way."));
        // The same labelling as the content pane.
        assert_eq!(Some(entry), load_backlog_content(&planning, dir));
    }

    /// One backlog item directory without a ROADMAP.md.
    fn item_dir(dir_name: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        let item = planning.join("phases").join(dir_name);
        std::fs::create_dir_all(&item).unwrap();
        (td, planning, item)
    }

    fn only_item(planning: &Path) -> BacklogItem {
        let mut items = parse_backlog_items(planning);
        assert_eq!(items.len(), 1);
        assert_eq!(count_backlog_dirs(planning), 1);
        items.remove(0)
    }

    fn title(planning: &Path) -> String {
        let item = only_item(planning);
        item.description.as_raw_for_logic_only().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn only_regular_md_files_of_an_item_are_read() {
        const DIR: &str = "999.1-some-idea";
        let (td, planning, item) = item_dir(DIR);
        let outside = td.path().join("outside.txt");
        std::fs::write(&outside, "# Elsewhere\n\nOTHER TEXT\n").unwrap();
        std::os::unix::fs::symlink(&outside, item.join("1-link.md")).unwrap();

        let alone = only_item(&planning);
        assert_eq!(alone.description.as_raw_for_logic_only(), "Some idea");
        assert_eq!(alone.path, None);
        assert_eq!(load_backlog_content(&planning, DIR), None);
        assert_eq!(backlog_dispatch_entry(&planning, DIR), None);

        let note = item.join("2-note.md");
        std::fs::write(&note, "# The note\n\nOWN TEXT\n").unwrap();
        let both = only_item(&planning);
        assert_eq!(both.description.as_raw_for_logic_only(), "The note");
        assert_eq!(both.path, Some(note));
        let content = load_backlog_content(&planning, DIR).unwrap();
        assert_eq!(content, "── 2-note.md ──\n\n# The note\n\nOWN TEXT");
        assert_eq!(backlog_dispatch_entry(&planning, DIR), Some(content));
    }

    #[test]
    fn an_oversized_md_file_is_left_out() {
        const DIR: &str = "999.1-some-idea";
        let (_td, planning, item) = item_dir(DIR);
        let big = std::fs::File::create(item.join("1-big.md")).unwrap();
        big.set_len((1 << 20) + 1).unwrap();
        std::fs::write(item.join("2-note.md"), "small\n").unwrap();
        let content = load_backlog_content(&planning, DIR).unwrap();
        assert_eq!(content, "── 2-note.md ──\n\nsmall");
    }

    #[test]
    fn the_title_is_the_roadmap_heading_without_id_and_backlog_marker() {
        let (_td, planning, item) = item_dir("999.1-a-different-slug");
        std::fs::write(item.join("999.1-CONTEXT.md"), "# Context\n").unwrap();
        for (heading, want) in [
            ("### Phase 999.1: Title (BACKLOG)", "Title"),
            ("### Phase 999.1 (BACKLOG): Title", "Title"),
            ("### Phase 999.1 - Title", "Title"),
            (
                "### Phase 999.1: Title (PROMOTED AND DELIVERED)",
                "Title (PROMOTED AND DELIVERED)",
            ),
            // No title of its own: the next source is asked.
            ("### Phase 999.1: (BACKLOG)", "Context"),
        ] {
            let roadmap =
                format!("## Backlog\n\n### Phase 999.10: Ten (BACKLOG)\n\n{heading}\n\nBody\n");
            std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
            assert_eq!(title(&planning), want, "{heading}");
        }
    }

    #[test]
    fn a_comment_in_frontmatter_or_a_code_block_is_not_a_title() {
        let (_td, planning, item) = item_dir("999.1-some-idea");
        let plan = item.join("999.1-01-PLAN.md");
        let text = "---\n# note\nphase: 999.1\n---\n\n```sh\n# install deps\n```\n";
        std::fs::write(&plan, text).unwrap();
        assert_eq!(title(&planning), "Some idea");
        std::fs::write(&plan, format!("{text}\n## Sub\n\n# The plan\n")).unwrap();
        assert_eq!(title(&planning), "The plan");
        std::fs::write(&plan, "---\n\n# After a break\n").unwrap();
        assert_eq!(title(&planning), "After a break", "no closing line");
    }
}
