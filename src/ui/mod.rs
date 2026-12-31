pub mod glyphs;
pub mod mouse;
pub mod roadmap_graph;
pub mod roadmap_view;
pub mod screens;

use crate::app::App;
use ratatui::style::Color;
use ratatui::Frame;

/// Lane hues by column for the Git graph and the Roadmap lanes (`LANE_PALETTE[l % len]`). No Red:
/// it marks Blocked and Stalled.
pub(crate) const LANE_PALETTE: [Color; 5] = [
    Color::Magenta,
    Color::Yellow,
    Color::Cyan,
    Color::Green,
    Color::Blue,
];

pub fn render(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if let Some(screen) = app.screen_stack.last() {
        screen.render(frame, area, &app.ctx);
    }
}

/// Census for the one-composition rule of `crate::text::render_for_terminal` under `src/ui/`.
#[cfg(test)]
mod tests {
    use crate::test_support::LOOK_ALIKE_PAIRS;
    // Aliased: the census would count a direct call in this file.
    use crate::text::display_identity as invisible_class_half;
    use crate::text::{render_for_terminal, strip_terminal_controls};

    /// Split in two so the census, which walks this file, does not count its own line.
    const CALL_HEAD: &str = "display_";
    const CALL_TAIL: &str = "identity(";

    /// The marker that makes a call a composition; split like [`CALL_HEAD`].
    const COMPOSED_HEAD: &str = "sanitize_";
    const COMPOSED_TAIL: &str = "render_line";

    const CALL_JOIN_LINES: usize = 4;

    /// A path the census does not report. One inside `src/ui/` that shields nothing is reported by
    /// [`stale_exemptions`].
    struct Exemption {
        path: &'static str,
        reason: &'static str,
        inside_walk: bool,
    }

    /// Never widen this list to make a violation pass.
    const EXEMPTIONS: [Exemption; 2] = [
        Exemption {
            path: "src/ui/screens/render_escape_guard.rs",
            // Worded WITHOUT the literal call construction: a reason string on
            // an executable line that spelled it would itself be a census hit.
            reason: "the probe module. It computes the EXPECTED escaped form of a \
                     hostile fixture and asserts a rendered screen buffer against \
                     it, so the bare escape there is an oracle, not a render \
                     site. Converting it would make the probe assert the \
                     implementation against itself.",
            inside_walk: true,
        },
        Exemption {
            path: "src/text.rs",
            reason: "the definition itself, and the ONE composition that wraps \
                     it. Outside the `src/ui/` walk, so it is never reached; \
                     listed here so its absence is a stated exemption rather \
                     than something a reader has to rediscover.",
            inside_walk: false,
        },
    ];

    /// `path:line` pairs another change still owns, subtracted from the census. A satisfied entry
    /// is reported, not failed.
    const WAVE_PENDING: [(&str, &str); 0] = [];

    fn collect_rs(
        dir: &std::path::Path,
        base: &std::path::Path,
        out: &mut Vec<(String, Vec<(usize, String)>)>,
    ) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                collect_rs(&path, base, out);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let relative = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let lines = text
                .lines()
                .enumerate()
                .map(|(index, line)| (index + 1, line.to_string()))
                .collect();
            out.push((relative, lines));
        }
    }

    fn ui_sources() -> Vec<(String, Vec<(usize, String)>)> {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(&base.join("src").join("ui"), &base, &mut files);
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    /// Join while parentheses are unbalanced, so a wrapped composition reads as one unit. The join
    /// starts only on a line with the whole needle, never on half of it.
    fn continues_onto_the_next_line(logical: &str) -> bool {
        logical.matches('(').count() > logical.matches(')').count()
    }

    /// A violation carries the needle without the composition marker in its logical unit. Comment
    /// lines are dropped.
    fn census(files: &[(String, Vec<(usize, String)>)]) -> Vec<(String, String)> {
        let call = format!("{CALL_HEAD}{CALL_TAIL}");
        let composed = format!("{COMPOSED_HEAD}{COMPOSED_TAIL}");
        let mut sites = Vec::new();
        for (path, lines) in files {
            for (index, (number, line)) in lines.iter().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                if !line.contains(&call) {
                    continue;
                }
                let mut logical = line.clone();
                let mut taken = 1;
                let mut ahead = index;
                while taken < CALL_JOIN_LINES
                    && ahead + 1 < lines.len()
                    && continues_onto_the_next_line(&logical)
                {
                    ahead += 1;
                    taken += 1;
                    let next = lines[ahead].1.trim();
                    if next.starts_with("//") {
                        continue;
                    }
                    logical.push(' ');
                    logical.push_str(next);
                }
                if logical.contains(&composed) {
                    continue;
                }
                sites.push((format!("{path}:{number}"), logical));
            }
        }
        sites
    }

    /// Shared by the live assert and its control.
    fn stale_exemptions(
        files: &[(String, Vec<(usize, String)>)],
        exemptions: &[Exemption],
    ) -> Vec<String> {
        let raw = census(files);
        exemptions
            .iter()
            .filter(|exemption| exemption.inside_walk)
            .filter(|exemption| {
                !raw.iter()
                    .any(|(site, _)| site.starts_with(&format!("{}:", exemption.path)))
            })
            .map(|exemption| {
                format!(
                    "STALE EXEMPTION: {} no longer contains an un-composed call, so the \
                     exemption shields nothing and must be removed. Its recorded reason was: {}",
                    exemption.path, exemption.reason
                )
            })
            .collect()
    }

    fn satisfied_pending(raw: &[(String, String)]) -> Vec<String> {
        WAVE_PENDING
            .iter()
            .filter(|(site, _)| !raw.iter().any(|(found, _)| found == site))
            .map(|(site, owner)| {
                format!(
                    "SATISFIED WAVE-PENDING: {site} is no longer un-composed — {owner} has \
                     landed. Remove the entry; keeping it hides that one line."
                )
            })
            .collect()
    }

    /// Needle occurrences per file, composed or not: the census's reach. A file without one is
    /// unseen, not cleared.
    fn needle_distribution(files: &[(String, Vec<(usize, String)>)]) -> Vec<(String, usize)> {
        let call = format!("{CALL_HEAD}{CALL_TAIL}");
        let mut distribution: Vec<(String, usize)> = files
            .iter()
            .filter_map(|(path, lines)| {
                let count = lines
                    .iter()
                    .filter(|(_, line)| !line.trim_start().starts_with("//"))
                    .filter(|(_, line)| line.contains(&call))
                    .count();
                (count > 0).then(|| (path.clone(), count))
            })
            .collect();
        distribution.sort_by(|a, b| a.0.cmp(&b.0));
        distribution
    }

    /// The reach as a checked number: equality fails both ways, so a file entering or leaving it is
    /// noticed. The calls in `render_escape_guard.rs` are oracles, not render sites.
    const MEASURED_REACH: [(&str, usize); 2] = [
        ("src/ui/screens/driver.rs", 1),
        ("src/ui/screens/render_escape_guard.rs", 3),
    ];

    /// Without this, a walk that read nothing would satisfy the reach pin.
    const UI_SOURCE_FLOOR: usize = 16;

    /// Checks escape calls, not render sites: a site applying neither class, or calling through an
    /// alias, is unseen.
    /// Render coverage rests on the `RenderAdjudicated` bound on [`super::screens::Screen`] and the
    /// probes in [`super::screens::render_escape_guard`].
    #[test]
    fn no_display_identity_call_under_ui_stands_outside_a_composition() {
        let files = ui_sources();
        assert!(
            !files.is_empty(),
            "the census walked src/ui/ and found no Rust source at all, so a \
             clean result here would be a walk that never looked"
        );

        assert!(
            files.len() >= UI_SOURCE_FLOOR,
            "the walk collected {} .rs files under src/ui/, below the measured \
             floor of {UI_SOURCE_FLOOR}. A walk that reads less than it did when \
             the reach was measured would match a shrunken distribution \
             trivially, so the pin below would be certifying a walk that stopped \
             looking rather than a tree that stopped violating.",
            files.len()
        );

        let reach = needle_distribution(&files);
        let pinned: Vec<(String, usize)> = MEASURED_REACH
            .iter()
            .map(|(path, count)| ((*path).to_string(), *count))
            .collect();

        println!(
            "CENSUS reach — executable needle occurrences per file ({} files, \
             {} occurrences): {reach:?}",
            reach.len(),
            reach.iter().map(|(_, count)| count).sum::<usize>()
        );

        assert_eq!(
            reach, pinned,
            "THE CENSUS'S REACH CHANGED. This is a BOOKKEEPING red with a \
             one-line repair: re-measure the distribution, update \
             `MEASURED_REACH`, and update the disclosed reach table in this \
             test's doc — all in the SAME commit, so the sentence and the \
             measurement cannot drift apart. Never relax this assertion.\n\
             \n\
             A SHRINK here is the property this doc describes actually \
             happening: a render site was converted to the single composed \
             call, which removes a needle and narrows what this census can \
             speak about at all. A GROWTH is a new escape call somewhere under \
             src/ui/ that did not exist when the reach was measured.\n\
             \n\
             The equality is checked in both directions on purpose, so a file \
             LEAVING the distribution is as much a finding as one entering it."
        );

        let raw = census(&files);

        println!(
            "CENSUS raw un-composed sites under src/ui/ ({}): {:?}",
            raw.len(),
            raw.iter().map(|(site, _)| site).collect::<Vec<_>>()
        );

        for report in satisfied_pending(&raw) {
            // Reported, never failed: see `WAVE_PENDING`.
            println!("{report}");
        }

        let outstanding: Vec<String> = raw
            .iter()
            .map(|(site, _)| site.clone())
            .filter(|site| {
                !EXEMPTIONS
                    .iter()
                    .any(|exemption| site.starts_with(&format!("{}:", exemption.path)))
            })
            .filter(|site| !WAVE_PENDING.iter().any(|(pending, _)| pending == site))
            .collect();

        assert_eq!(
            outstanding.len(),
            0,
            "{} executable call sites under src/ui/ apply the \
             invisible-formatting half alone, and `crate::text::render_for_terminal`'s \
             doc claims to be THE one composition of the two classes. Sites: {outstanding:?}. \
             A site that applies one half is open in the other direction: \
             `General_Category=Cf` union `Default_Ignorable_Code_Point` is not `Cc`, and \
             `ESC` is `Cc` and in neither of the first two. The repair is to call \
             `crate::text::render_for_terminal`, or to compose on the same logical line \
             with `{COMPOSED_HEAD}{COMPOSED_TAIL}` where the display cap is also wanted — \
             not to soften the claim.",
            outstanding.len()
        );
    }

    /// The rule is about the construction, not the identifier: a real composition, read from disk,
    /// must not be reported.
    #[test]
    fn the_census_does_not_report_a_composed_call() {
        let files = ui_sources();
        let raw = census(&files);
        let call = format!("{CALL_HEAD}{CALL_TAIL}");
        let composed = format!("{COMPOSED_HEAD}{COMPOSED_TAIL}");

        let mut compositions: Vec<String> = Vec::new();
        for (path, lines) in &files {
            for (number, line) in lines {
                if !line.trim_start().starts_with("//")
                    && line.contains(&call)
                    && line.contains(&composed)
                {
                    compositions.push(format!("{path}:{number}"));
                }
            }
        }

        assert!(
            !compositions.is_empty(),
            "no in-tree composition was found to drive this arm, so a green \
             result would prove nothing. The deliberate second composition lives \
             in `screens/driver.rs`, which caps agent prose as well as escaping \
             it."
        );

        for site in &compositions {
            assert!(
                !raw.iter().any(|(found, _)| found == site),
                "the census reported {site}, which composes both classes on one \
                 logical line. That would make the rule a ban on an identifier \
                 rather than on the un-composed construction, and the next author \
                 would satisfy it with a rename. Reported: {:?}",
                raw.iter().map(|(site, _)| site).collect::<Vec<_>>()
            );
        }
    }

    /// This module is walked too and must not become a hit.
    #[test]
    fn the_census_cannot_report_itself() {
        let files = ui_sources();
        let raw = census(&files);
        assert!(
            !raw.iter()
                .any(|(site, _)| site.starts_with("src/ui/mod.rs:")),
            "the census reported its own module. Its needle halves have been \
             respelled into something that matches this file, so every future \
             green is the census certifying itself. Reported: {:?}",
            raw.iter().map(|(site, _)| site).collect::<Vec<_>>()
        );
    }

    /// An exemption that shields nothing is a hole: a synthetic one must be reported, the real list
    /// must be clean.
    #[test]
    fn a_stale_exemption_is_reported() {
        let files = ui_sources();

        let synthetic = [Exemption {
            path: "src/ui/screens/help.rs",
            reason: "a synthetic exemption on a file with nothing to exempt",
            inside_walk: true,
        }];
        let reported = stale_exemptions(&files, &synthetic);
        assert_eq!(
            reported.len(),
            1,
            "a synthetic exemption on a file that contains no un-composed call \
             must be reported as stale; got {reported:?}"
        );
        assert!(
            reported[0].contains("src/ui/screens/help.rs"),
            "the stale report must name the path; got {reported:?}"
        );
        println!("{}", reported[0]);

        assert!(
            stale_exemptions(&files, &EXEMPTIONS).is_empty(),
            "an exemption in the live list no longer shields anything: {:?}",
            stale_exemptions(&files, &EXEMPTIONS)
        );
    }

    /// A control-class fixture: `ESC`, `TAB`, `DEL` and a C1 byte, none of which
    /// the invisible-formatting half answers for.
    const CONTROL_FIXTURES: [&str; 4] = ["demo\u{1b}[31mred", "a\tb", "x\u{7f}y", "gsd\u{9b}run"];

    /// Both directions: clean values render unchanged, and control fixtures do not, so the
    /// composition is no no-op.
    #[test]
    fn the_conversion_is_a_no_op_on_clean_values_and_is_not_on_control_values() {
        let mut clean: Vec<&str> = Vec::new();
        for (visible, look_alike) in LOOK_ALIKE_PAIRS {
            clean.push(visible);
            clean.push(look_alike);
        }
        clean.extend([
            "demo",
            "2.1",
            "20",
            "/gsd:progress",
            "2026-08-19T12-00-00Z-aaaa",
            "clean /tmp/project",
        ]);

        for value in &clean {
            assert_eq!(
                render_for_terminal(value).as_ref(),
                invisible_class_half(value),
                "{value:?} carries no control character, so the added half is \
                 the identity on it and the conversion must be \
                 behaviour-preserving. If this fails, converting nine render \
                 sites changed what the dashboard shows for ordinary values."
            );
            assert_eq!(
                strip_terminal_controls(value),
                *value,
                "{value:?} was chosen as a CLEAN fixture; if the control pass \
                 changes it, the equality above is vacuous"
            );
        }

        for value in CONTROL_FIXTURES {
            assert_ne!(
                render_for_terminal(value).as_ref(),
                invisible_class_half(value),
                "{value:?} carries a control character, and the conversion must \
                 render it DIFFERENTLY. If this passes as an equality, the \
                 conversion is a no-op at every one of the nine files and the \
                 census would be certifying a rename."
            );
        }
    }

    /// ratatui drops `char::is_control` graphemes before a cell exists; the census doc relies on
    /// it.
    #[test]
    fn ratatui_drops_a_c1_grapheme_before_a_cell_exists() {
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;

        let mut with_c1 = Buffer::empty(Rect::new(0, 0, 20, 1));
        with_c1.set_string(0, 0, "2\u{9b}1", ratatui::style::Style::default());
        let mut without_c1 = Buffer::empty(Rect::new(0, 0, 20, 1));
        without_c1.set_string(0, 0, "21", ratatui::style::Style::default());
        assert_eq!(
            with_c1, without_c1,
            "ratatui is expected to drop the C1 grapheme outright, which is the \
             stated basis for calling an un-composed site a claim defect rather \
             than a live leak. If this ever fails the dependency has changed and \
             the residual named in this module's census doc has moved — that is \
             the whole point of measuring it here."
        );
    }

    /// The same two directions for a `.planning/queue.md` value, through the function that draws
    /// the confirm footer.
    #[test]
    fn the_queue_delete_prompt_is_unchanged_for_a_clean_command_and_changed_for_a_control_one() {
        use super::screens::queue_delete_confirm::prompt_text;

        /// Oracle: the invisible half alone, same cap and truncation.
        fn prompt_text_before_the_conversion(command_text: &str) -> String {
            const CAP: usize = 50;
            const KEEP: usize = 47;
            let escaped = invisible_class_half(command_text);
            let display_text = if escaped.chars().count() > CAP {
                format!("{}...", escaped.chars().take(KEEP).collect::<String>())
            } else {
                escaped
            };
            format!("  Remove \"{}\" from queue? [y/n]", display_text)
        }

        let clean = "/gsd:execute-phase 21";
        assert_eq!(
            prompt_text(clean),
            prompt_text_before_the_conversion(clean),
            "a clean queued command must produce a byte-identical prompt before \
             and after the added control-stripping half"
        );

        // `\u{9b}` is the C1 CSI, which only the control half replaces.
        let hostile = "/gsd:execute-phase\u{9b}2K 21";
        assert_ne!(
            prompt_text(hostile),
            prompt_text_before_the_conversion(hostile),
            "a queued command carrying a C1 control must produce a DIFFERENT \
             prompt once both classes are composed; equality here would mean the \
             conversion is a no-op at this render site"
        );
        assert!(
            prompt_text_before_the_conversion(hostile).contains('\u{9b}'),
            "the oracle must actually carry the control character through, or \
             the inequality above proves nothing"
        );
        assert!(
            !prompt_text(hostile).contains('\u{9b}'),
            "no C1 control may survive into the prompt a human confirms"
        );
    }

    /// The same two directions for the current-phase name in the Roadmap detail pane's cells.
    #[test]
    fn the_roadmap_view_renders_a_clean_phase_name_unchanged_and_a_control_one_differently() {
        use super::roadmap_graph::{layout_list, CursorTarget, ListInput, ListNode};
        use super::roadmap_view::{panes, RoadmapView, RoadmapViewState};
        use crate::state_reader::PhaseMarker;
        use ratatui::buffer::Buffer;
        use ratatui::layout::Rect;
        use ratatui::widgets::StatefulWidget;
        use std::collections::HashSet;

        /// `(the detail pane's name line inside its border, every cell)`.
        fn rendered(name: &str) -> (String, String) {
            let deps: Vec<String> = Vec::new();
            let input = ListInput {
                nodes: vec![ListNode {
                    id: "1",
                    name,
                    deps: &deps,
                    band: None,
                    marker: PhaseMarker::Current,
                    done: false,
                    plans: None,
                    goal: None,
                    planned: false,
                    badge: None,
                    scope: None,
                }],
                bands: Vec::new(),
            };
            let model = layout_list(&input, &HashSet::new());
            let cursor = CursorTarget::Phase("1".to_string());
            let area = Rect::new(0, 0, 120, 20);
            let mut buffer = Buffer::empty(area);
            StatefulWidget::render(
                RoadmapView {
                    model: &model,
                    cursor: Some(&cursor),
                    line_below: None,
                },
                area,
                &mut buffer,
                &mut RoadmapViewState::default(),
            );
            let (_, detail) = panes(area);
            // Row 0 is the border; row 1 the name line, between `│ ` and ` │`.
            let name_line: String = (detail.x + 2..detail.right() - 2)
                .map(|x| buffer.cell((x, detail.y + 1)).map_or(" ", |c| c.symbol()))
                .collect();
            let all = buffer
                .content()
                .iter()
                .map(ratatui::buffer::Cell::symbol)
                .collect();
            (name_line.trim_end().to_string(), all)
        }

        let clean = "Injection Hardening";
        assert_eq!(String::from(render_for_terminal(clean)), clean);
        let (clean_line, clean_text) = rendered(clean);
        assert_eq!(
            clean_line, clean,
            "a clean phase name must reach the cells verbatim"
        );

        let hostile = "Injection\u{1b}[31m \u{202E}Hardening";
        let shown = String::from(render_for_terminal(hostile));
        assert_ne!(shown, hostile, "the fixture must need escaping");
        let (hostile_line, hostile_text) = rendered(hostile);
        assert_eq!(
            hostile_line, shown,
            "the hostile name must arrive as its render_for_terminal form"
        );
        assert!(!hostile_text.contains('\u{1b}') && !hostile_text.contains('\u{202E}'));
        assert_ne!(hostile_line, clean_line);
        assert_ne!(hostile_text, clean_text);
    }
}
