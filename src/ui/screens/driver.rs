//! The Driver tab's shared pane helpers, used by `driver_run.rs`, the steering screens and the
//! launch form.
//! Safety rule: status words, glyphs, colors and sort keys come from recorded evidence (lock,
//! written status, heartbeat), never from the agent's own prose, which may appear as content but
//! carries no authority.

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::{sanitize_render_line, DRIVER_OUTPUT_RING_LINES};

/// Two-cell indent plus `[D]---[R]---[P]---[E 123/456]---[V]` = 37. A pane narrower than this clips
/// `[V]`, making a verified project look mid-pipeline.
pub const PIPELINE_LINE_MAX_CELLS: u16 = 37;

/// A `Constraint::Min`, never a bare percentage, so `[V]` survives at every two-pane width.
pub const DRIVER_DETAIL_MIN_CELLS: u16 = PIPELINE_LINE_MAX_CELLS + 2;

/// Below this, 40% for the list leaves the detail under its floor, so the list is dropped.
pub const DRIVER_TWO_PANE_MIN_CELLS: u16 = 60;

const INDICATOR_FOLLOWING: &str = "[following]";

/// Past this it says `+999`, so the field does not widen under the reader.
const SCROLLED_DISPLAY_MAX: usize = 999;

/// The buffer is bounded and drops early lines; say so rather than lose them silently.
pub(super) fn ring_overflow_notice(dropped: u64) -> String {
    format!("\u{2026} {dropped} earlier lines dropped (buffer holds {DRIVER_OUTPUT_RING_LINES})")
}

pub(super) const DRY_RUN_LOADING: &str = "Loading...";

/// DIM on the default foreground adapts to light and dark themes; `DarkGray` vanishes on Solarized
/// Dark, `Gray` on light ones. State colors stay `DarkGray`.
pub(super) fn label_style() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// Renders as [`label_style`]; muted rows differ by their parentheses.
pub(super) fn muted_style() -> Style {
    Style::default().add_modifier(Modifier::DIM)
}

/// Capped composition of BOTH escape classes: `sanitize_render_line` handles only control
/// characters, not invisible-formatting ones (`U+202E`, tags). A census test keeps unconverted
/// calls out.
pub(super) fn shown_capped(value: &str) -> String {
    crate::text::display_identity(&sanitize_render_line(value))
}

/// The detail takes `Constraint::Min`, never a percentage, so `[V]` is not clipped; below the
/// two-pane floor the list is `None` but selection still moves.
pub(super) fn driver_panes(area: Rect) -> (Option<Rect>, Rect) {
    if area.width < DRIVER_TWO_PANE_MIN_CELLS {
        return (None, area);
    }
    let panes = Layout::horizontal([
        Constraint::Percentage(40),
        Constraint::Min(DRIVER_DETAIL_MIN_CELLS),
    ])
    .split(area);
    (Some(panes[0]), panes[1])
}

/// Reachable only in experimental sessions, so unconditional. The narrow tier keeps the run's own
/// title instead.
pub(super) const DRIVER_PANE_TITLE: &str = " Driver \u{2014} EXPERIMENTAL ";

/// The run list's rows and the LOG pane, for mouse hits.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct DriverTabRegions {
    pub list: Option<crate::ui::mouse::ListRegion>,
    pub output: Option<Rect>,
}

/// Deliberately not "paused", which means a HANDOFF is present.
pub fn follow_indicator(following: bool, below: usize) -> (String, Color) {
    if following {
        (INDICATOR_FOLLOWING.to_string(), Color::Green)
    } else if below > SCROLLED_DISPLAY_MAX {
        (format!("[scrolled +{SCROLLED_DISPLAY_MAX}]"), Color::Yellow)
    } else {
        (format!("[scrolled +{below}]"), Color::Yellow)
    }
}

pub(super) fn pane_header_line(
    name: &str,
    width: u16,
    indicator: &str,
    color: Color,
) -> Line<'static> {
    let head = format!("\u{2500}\u{2500} {name} ");
    let tail_cells = indicator.chars().count() + 4; // ` ` + indicator + ` ──`
    let pad = usize::from(width)
        .saturating_sub(head.chars().count())
        .saturating_sub(tail_cells);
    Line::from(vec![
        Span::styled(format!("{head}{}", "\u{2500}".repeat(pad)), label_style()),
        Span::raw(" "),
        Span::styled(indicator.to_string(), Style::default().fg(color)),
        Span::styled(" \u{2500}\u{2500}", label_style()),
    ])
}

#[cfg(test)]
mod tests {
    use super::super::detail::ViewportMetrics;
    use super::super::ProjectViewCache;
    use super::*;
    use ratatui::Frame;
    use std::cell::Cell;

    fn render_driver_tab(
        frame: &mut Frame,
        area: Rect,
        alias: &str,
        cache: Option<&ProjectViewCache>,
        viewport: &Cell<ViewportMetrics>,
        list_offset: &Cell<usize>,
    ) -> DriverTabRegions {
        super::super::driver_run::render_launcher_tab(
            frame,
            area,
            alias,
            cache,
            viewport,
            list_offset,
        )
    }

    fn text(line: &Line<'static>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    /// Split so this file is not a hit in its own census.
    const CENSUS_NEEDLE_HEAD: &str = "sanitize_";
    const CENSUS_NEEDLE_TAIL: &str = "render_line(";

    const CENSUS_FILES: [&str; 2] = [
        "src/ui/screens/driver.rs",
        "src/ui/screens/driver_confirm.rs",
    ];

    /// Naming either on the same logical line composes the control-class call.
    const CENSUS_COMPOSERS: [&str; 2] = ["display_identity", "render_for_terminal"];

    /// Logical lines end where delimiters balance. Structure, not proximity: a nearby composer from
    /// another statement would hide an uncomposed call.
    fn logical_lines(source: &str) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        let mut current = String::new();
        let mut first = 0usize;
        let mut depth: i32 = 0;
        let mut in_string = false;
        let mut escaped = false;

        for (index, raw) in source.lines().enumerate() {
            let trimmed = raw.trim();
            if current.is_empty() && (trimmed.is_empty() || trimmed.starts_with("//")) {
                continue;
            }
            if trimmed.starts_with("//") {
                continue;
            }
            if current.is_empty() {
                first = index + 1;
            } else {
                current.push(' ');
            }
            current.push_str(trimmed);

            for c in trimmed.chars() {
                if escaped {
                    escaped = false;
                    continue;
                }
                // Parens and brackets only: counting braces would merge a whole function body into
                // one line and hide a planted call.
                match c {
                    '\\' if in_string => escaped = true,
                    '"' => in_string = !in_string,
                    '(' | '[' if !in_string => depth += 1,
                    ')' | ']' if !in_string => depth -= 1,
                    _ => {}
                }
            }

            let closes = trimmed.ends_with(';') || trimmed.ends_with('{') || trimmed.ends_with('}');
            if depth <= 0 && !in_string && closes {
                out.push((first, std::mem::take(&mut current)));
                depth = 0;
            }
        }
        if !current.is_empty() {
            out.push((first, current));
        }
        out
    }

    /// `file:line` of every uncomposed `sanitize_render_line` in production lines; test code is
    /// skipped.
    fn composition_census() -> Vec<String> {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut sites = Vec::new();

        for relative in CENSUS_FILES {
            let source = std::fs::read_to_string(base.join(relative))
                .unwrap_or_else(|e| panic!("the census must be able to read {relative}: {e}"));
            sites.extend(census_sites_in(relative, &production_slice(&source)));
        }
        sites
    }

    /// Only a test *module* ends the scanned slice: cutting at a test-only helper would silently
    /// drop every line after it.
    fn test_module_marker_lines(source: &str) -> Vec<usize> {
        let lines: Vec<&str> = source.lines().collect();
        let mut markers = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            // `starts_with` at index 0 is the column-zero test.
            if !line.starts_with("#[cfg(test)]") {
                continue;
            }
            let follows_a_module = lines[index + 1..]
                .iter()
                .find(|later| !later.trim().is_empty())
                .is_some_and(|declaration| declares_a_module(declaration));
            if follows_a_module {
                markers.push(index);
            }
        }
        markers
    }

    fn declares_a_module(line: &str) -> bool {
        let trimmed = line.trim_start();
        let rest = trimmed.strip_prefix("pub").map_or(trimmed, |after| {
            let after = if after.starts_with('(') {
                after.split_once(')').map_or(after, |(_, tail)| tail)
            } else {
                after
            };
            after.trim_start()
        });
        rest.starts_with("mod ")
    }

    fn production_slice(source: &str) -> String {
        let lines: Vec<&str> = source.lines().collect();
        let end = test_module_marker_lines(source)
            .first()
            .copied()
            .unwrap_or(lines.len());
        lines[..end].join("\n")
    }

    /// Shared with the laundering test, so it exercises the real code.
    fn census_sites_in(label: &str, production: &str) -> Vec<String> {
        let needle = format!("{CENSUS_NEEDLE_HEAD}{CENSUS_NEEDLE_TAIL}");
        let mut sites = Vec::new();
        for (number, logical) in logical_lines(production) {
            if !logical.contains(&needle) {
                continue;
            }
            // Judged per occurrence: one composed `match` arm must not excuse its bare sibling.
            if logical
                .match_indices(&needle)
                .all(|(at, _)| occurrence_is_composed(&logical[..at]))
            {
                continue;
            }
            sites.push(format!("{label}:{number}"));
        }
        sites
    }

    /// Composed only if, after path qualifiers, the text before the call ends with a composer and
    /// `(`. A composition split across statements reads as uncomposed, a loud false positive:
    /// inline it, never soften the rule.
    fn occurrence_is_composed(before: &str) -> bool {
        let trimmed = strip_trailing_path_qualifiers(before).trim_end();
        CENSUS_COMPOSERS.iter().any(|composer| {
            let open = format!("{composer}(");
            trimmed.ends_with(&open) || trimmed.ends_with(&format!("{open}&"))
        })
    }

    fn strip_trailing_path_qualifiers(text: &str) -> &str {
        let mut cut = text;
        while let Some(head) = cut.strip_suffix("::") {
            let mut boundary = head.len();
            for (index, character) in head.char_indices().rev() {
                if character.is_alphanumeric() || character == '_' {
                    boundary = index;
                } else {
                    break;
                }
            }
            if boundary == head.len() {
                return cut;
            }
            cut = &head[..boundary];
        }
        cut
    }

    /// Two `match` arms, one bare and one composed, built at runtime so this file is not a hit.
    fn laundering_fixture() -> String {
        let needle = format!("{CENSUS_NEEDLE_HEAD}{CENSUS_NEEDLE_TAIL}");
        let composer = CENSUS_COMPOSERS[0];
        format!(
            "fn render(action: Action) -> Vec<String> {{\n\
             match action {{\n\
             Action::Bare => vec![{needle}value)],\n\
             Action::Composed => vec![{composer}(&{needle}other))],\n\
             }}\n\
             }}\n"
        )
    }

    /// The verdict is per innermost call, not per joined unit: a composed `match` arm must not
    /// clear its bare sibling.
    #[test]
    fn a_composed_arm_does_not_launder_its_un_composed_sibling() {
        let fixture = laundering_fixture();
        let needle = format!("{CENSUS_NEEDLE_HEAD}{CENSUS_NEEDLE_TAIL}");

        // Both arms must be one logical unit, or the control passes for the wrong reason.
        let units = logical_lines(&fixture);
        let joined: Vec<&(usize, String)> = units
            .iter()
            .filter(|(_, text)| text.matches(&needle).count() == 2)
            .collect();
        assert_eq!(
            joined.len(),
            1,
            "the fixture must join both arms into exactly one logical unit, or \
             the laundering it reproduces is not the laundering that was \
             measured. Units: {units:?}"
        );

        let sites = census_sites_in("fixture.rs", &fixture);
        assert_eq!(
            sites,
            vec!["fixture.rs:3".to_string()],
            "the census did not report the BARE arm of a two-arm match whose \
             sibling is composed. A verdict taken over the joined unit answers \
             a question about the unit, not about the calls inside it, so the \
             composed arm launders its sibling and `U+202E`, `U+00AD` and the \
             `U+E0000..U+E007F` tag block reach a terminal cell from a site the \
             census calls clean. The verdict has to be taken at each occurrence, \
             from the characters immediately preceding it."
        );
    }

    /// Stops an uncomposed call returning to these files; non-vacuity arms check both were read. A
    /// new third file is not covered; the render-escape probe is.
    #[test]
    fn no_executable_control_class_call_in_these_two_files_stands_outside_a_composition() {
        let needle = format!("{CENSUS_NEEDLE_HEAD}{CENSUS_NEEDLE_TAIL}");

        // Neither half spells the needle.
        assert!(
            !CENSUS_NEEDLE_HEAD.contains(&needle) && !CENSUS_NEEDLE_TAIL.contains(&needle),
            "the needle halves must be meaningless apart, or this census reports \
             its own source"
        );
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let own = std::fs::read_to_string(base.join(CENSUS_FILES[0])).expect("own source");
        for line in own.lines() {
            if line.contains("CENSUS_NEEDLE_HEAD:") || line.contains("CENSUS_NEEDLE_TAIL:") {
                assert!(
                    !line.contains(&needle),
                    "a needle-half declaration line spells the whole needle, so \
                     the census can report itself: {line:?}"
                );
            }
        }

        // Non-vacuity: the walk read real source.
        for relative in CENSUS_FILES {
            let source = std::fs::read_to_string(base.join(relative))
                .unwrap_or_else(|e| panic!("the census must be able to read {relative}: {e}"));
            assert!(
                source.lines().count() > 100,
                "{relative} read as {} lines, so a clean census would be a walk \
                 that never looked",
                source.lines().count()
            );
        }

        // Exactly one column-zero test module per file, so the cut cannot silently swallow code.
        for relative in CENSUS_FILES {
            let source = std::fs::read_to_string(base.join(relative))
                .unwrap_or_else(|e| panic!("the census must be able to read {relative}: {e}"));
            let markers = test_module_marker_lines(&source);
            let numbered: Vec<usize> = markers.iter().map(|index| index + 1).collect();
            assert_eq!(
                markers.len(),
                1,
                "{relative} carries {} column-zero `#[cfg(test)]` markers whose \
                 following declaration is a MODULE, at line(s) {numbered:?}. The \
                 census cuts at the FIRST one, so a second means every line \
                 after it is dropped from the scan without anything saying so — \
                 the silent kill switch this assertion exists to make loud. \
                 Either fold the modules together or state, here, which one the \
                 census is meant to stop at and why.",
                markers.len()
            );
        }

        // Counted over the slice the census walks, or the zero below could mean nothing to find.
        const PRODUCTION_NEEDLE_UNITS: usize = 1;
        const PRODUCTION_NEEDLE_OCCURRENCES: usize = 1;
        const WHOLE_FILE_NEEDLE_LINES: usize = 2;

        let mut units = 0usize;
        let mut occurrences = 0usize;
        let mut whole_file = 0usize;
        for relative in CENSUS_FILES {
            let source = std::fs::read_to_string(base.join(relative))
                .unwrap_or_else(|e| panic!("the census must be able to read {relative}: {e}"));
            whole_file += source
                .lines()
                .filter(|l| !l.trim_start().starts_with("//") && l.contains(&needle))
                .count();
            for (_, logical) in logical_lines(&production_slice(&source)) {
                let found = logical.matches(&needle).count();
                if found > 0 {
                    units += 1;
                    occurrences += found;
                }
            }
        }
        assert!(
            occurrences > 0,
            "the census found NO executable call to the control-class function \
             in the production slice of either file, so its zero below says \
             nothing about composition"
        );
        assert_eq!(
            (units, occurrences, whole_file),
            (
                PRODUCTION_NEEDLE_UNITS,
                PRODUCTION_NEEDLE_OCCURRENCES,
                WHOLE_FILE_NEEDLE_LINES
            ),
            "the census's non-vacuity totals moved. These are MEASURED numbers, \
             not targets: re-measure them, say in this comment why they changed, \
             and check that the change is a site being added or removed rather \
             than the slice quietly shifting under the census."
        );

        let sites = composition_census();
        assert_eq!(
            sites.len(),
            0,
            "{} executable call(s) to the control-class sanitiser in these two \
             files stand OUTSIDE a composition. Sites: {sites:?}. That function \
             answers only the CONTROL class — `ESC`/C0/`DEL`/C1 — so a site \
             using it alone lets `U+202E`, `U+00AD` and the `U+E0000..U+E007F` \
             tag block reach a terminal cell. Compose it with `display_identity` \
             (or use `shown_capped` / `render_for_terminal`). This is IN-01: the \
             claim that every site was converted is checked here rather than \
             asserted in a doc comment.",
            sites.len()
        );
    }

    /// Both `LOOK_ALIKE_PAIRS` members, control-class fixtures and two above-the-cap inputs.
    fn composition_fixtures() -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (clean, hostile) in crate::test_support::LOOK_ALIKE_PAIRS {
            out.push(clean.to_string());
            out.push(hostile.to_string());
        }
        for control in [
            "\u{1b}[31mred\u{1b}[0m",
            "\u{9b}31m",
            "\u{9d}0;title\u{9c}",
            "\u{90}payload\u{9c}",
            "a\u{0}b",
            "tab\there",
            "del\u{7f}gone",
        ] {
            out.push(control.to_string());
        }
        out.push("an ordinary line of agent prose".to_string());
        // Above the cap, where "cap then escape" and "escape then cap" could differ.
        let over = super::super::DRIVER_OUTPUT_LINE_CELLS + 50;
        out.push("x".repeat(over));
        out.push(format!("{}\u{e0041}", "y".repeat(over)));
        out.push(format!("\u{e0041}{}", "z".repeat(over)));
        out
    }

    /// `shown()` and `shown_capped` order cap and escape differently; pinned equal, plus one
    /// fixture the composition changes so two identities cannot pass.
    #[test]
    fn the_wrapped_line_composition_equals_shown_capped() {
        for raw in composition_fixtures() {
            let via_carrier = crate::text::Untrusted::from_untrusted_source(
                super::super::sanitize_render_line(&raw),
            )
            .shown()
            .to_string();
            let via_call = shown_capped(&raw);
            assert_eq!(
                via_carrier, via_call,
                "the buffered line's carrier and the render-site call must agree \
                 on every input, or the retype silently changed what the output \
                 pane shows. input={raw:?}"
            );
        }

        // `LOOK_ALIKE_PAIRS[4].1` carries the tag character `U+E0041`.
        let (_, tag_bearing) = crate::test_support::LOOK_ALIKE_PAIRS[4];
        assert_ne!(
            shown_capped(tag_bearing),
            tag_bearing,
            "the composition must CHANGE at least one fixture, or the equality \
             above is two identity functions agreeing and would pass forever"
        );
        assert_eq!(
            shown_capped(tag_bearing),
            "demoU+E0041",
            "and what it changes it into is the escaped spelling, not merely \
             something different"
        );
    }

    /// `dropped` and `record_truncated` are the only evidence output was lost, so their counts are
    /// pinned.
    #[test]
    fn the_retype_left_the_rings_accounting_where_it_was() {
        use super::super::{
            DriverLineKind, DriverOutput, DRIVER_OUTPUT_RECORD_MAX_LINES, DRIVER_OUTPUT_RING_LINES,
        };

        let overshoot = 37usize;
        let mut buf = DriverOutput::default();
        for i in 0..(DRIVER_OUTPUT_RING_LINES + overshoot) {
            buf.push_record(DriverLineKind::Output, &format!("line {i}"));
        }
        assert_eq!(
            buf.len(),
            DRIVER_OUTPUT_RING_LINES,
            "the ring is still bounded at its cap after the retype"
        );
        assert_eq!(
            buf.dropped(),
            overshoot as u64,
            "dropped must still count every evicted line: the count is the whole \
             mechanism the render layer has for admitting the loss"
        );
        assert!(
            !buf.record_truncated(),
            "no single record here exceeded the per-record cap"
        );

        let mut cut = DriverOutput::default();
        let long: String = (0..(DRIVER_OUTPUT_RECORD_MAX_LINES + 10))
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        cut.push_record(DriverLineKind::Output, &long);
        assert!(
            cut.record_truncated(),
            "record_truncated must still fire when one record is cut at the \
             per-record cap"
        );
        assert_eq!(
            cut.len(),
            DRIVER_OUTPUT_RECORD_MAX_LINES,
            "and the cut must still be at exactly the per-record cap"
        );
    }

    #[test]
    fn the_sub_sixty_tier_returns_a_single_pane() {
        let narrow = Rect::new(0, 0, DRIVER_TWO_PANE_MIN_CELLS - 1, 24);
        let (list, detail) = driver_panes(narrow);
        assert!(
            list.is_none(),
            "the run list must be dropped below 60 columns"
        );
        assert_eq!(detail, narrow);

        let wide = Rect::new(0, 0, DRIVER_TWO_PANE_MIN_CELLS, 24);
        let (list, detail) = driver_panes(wide);
        assert!(list.is_some(), "two panes at exactly 60 columns");
        assert!(
            detail.width >= DRIVER_DETAIL_MIN_CELLS,
            "the detail pane fell below its floor at 60 columns: {}",
            detail.width
        );
    }

    #[test]
    fn the_follow_indicator_says_whether_the_pane_follows_or_is_scrolled() {
        let (word, color) = follow_indicator(true, 0);
        assert_eq!(word, INDICATOR_FOLLOWING);
        assert_eq!(color, Color::Green);

        let (word, color) = follow_indicator(false, 42);
        assert_eq!(word, "[scrolled +42]");
        assert_eq!(color, Color::Yellow);
        assert!(!word.contains("paused"));

        let (word, _) = follow_indicator(false, 100_000);
        assert_eq!(word, "[scrolled +999]");
    }

    /// The dashes give way, never the state word.
    #[test]
    fn the_output_header_keeps_its_indicator_at_every_width() {
        for width in [20u16, 39, 60, 80, 120] {
            let rendered = text(&pane_header_line(
                "output",
                width,
                INDICATOR_FOLLOWING,
                Color::Green,
            ));
            assert!(
                rendered.contains(INDICATOR_FOLLOWING),
                "the indicator was dropped at {width} columns: {rendered:?}"
            );
            assert!(
                rendered.starts_with("\u{2500}\u{2500} output"),
                "{rendered:?}"
            );
        }
    }

    fn launcher_row(id: &str) -> crate::state_reader::driver_frontmatter::DriverRunEntry {
        use crate::state_reader::driver_frontmatter::{
            parse_driver_frontmatter, DerivedStatus, DriverRunView, RunStatus,
        };
        let mut frontmatter = parse_driver_frontmatter(include_str!(
            "../../../tests/fixtures/driverctl/direction/s003-run1b.md"
        ))
        .expect("the spike fixture parses");
        frontmatter.run_id = id.to_string();
        (
            id.to_string(),
            Ok(DriverRunView {
                frontmatter,
                derived: DerivedStatus::AsWritten(RunStatus::Done),
            }),
        )
    }

    /// Read from a render buffer, not the constant, at both title sites including the empty pane.
    #[test]
    fn the_driver_pane_title_carries_the_experimental_marker_with_and_without_runs() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let dir = tempfile::tempdir().expect("temp dir");
        let alias = super::super::driver_confirm::tests::ALIAS;

        for (label, runs) in [
            ("no runs yet", Vec::new()),
            ("one finished run", vec![launcher_row("20261020-a")]),
        ] {
            let (mut ctx, _rx) = super::super::driver_confirm::tests::ctx_with_project(dir.path());
            let cache = ctx.view_cache.entry(alias.to_string()).or_default();
            cache.launcher_runs = runs;
            cache.launcher_listed = true;

            let viewport = Cell::default();
            let mut terminal =
                Terminal::new(TestBackend::new(100, 20)).expect("TestBackend terminal");
            terminal
                .draw(|frame| {
                    let area = frame.area();
                    render_driver_tab(
                        frame,
                        area,
                        alias,
                        ctx.view_cache.get(alias),
                        &viewport,
                        &Cell::new(0),
                    );
                })
                .expect("draw the driver tab");

            let buffer = terminal.backend().buffer().clone();
            let scraped: Vec<String> = (0..20)
                .map(|y| {
                    (0..100)
                        .map(|x| {
                            buffer
                                .cell((x, y))
                                .map(|cell| cell.symbol())
                                .unwrap_or(" ")
                                .to_string()
                        })
                        .collect::<String>()
                })
                .collect();

            assert!(
                scraped.iter().any(|row| row.contains("EXPERIMENTAL")),
                "the Driver pane ({label}) must carry the EXPERIMENTAL marker \
                 where the user can read it (D3): {scraped:#?}"
            );
            assert!(
                scraped.iter().any(|row| row.contains("Driver")),
                "and it must still say which pane it is: {scraped:#?}"
            );
        }
    }
}
