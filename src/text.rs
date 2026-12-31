//! Free text may carry any script, so it gets a deny-list derived from Unicode data; identities get
//! the allow-list [`is_identity_char`], which cannot be one code point short. `str::trim` sees
//! neither `U+200B` nor `U+FEFF`.

use icu_properties::props::{DefaultIgnorableCodePoint, GeneralCategory};
use icu_properties::{
    CodePointMapData, CodePointMapDataBorrowed, CodePointSetData, CodePointSetDataBorrowed,
};

/// False for empty values and those made only of whitespace, control or invisible-class characters;
/// not a safety check.
/// Gap: in free text other blank-rendering characters (`U+2800`, `U+E000`, `U+0378`, a lone
/// `U+0301`) pass; [`is_identity_char`] refuses them for identities.
pub fn carries_visible_content(value: &str) -> bool {
    value
        .chars()
        .any(|c| !(c.is_whitespace() || c.is_control() || is_invisible_formatting_char(c)))
}

/// `General_Category=Cf` or `Default_Ignorable_Code_Point`, from `icu_properties`; no literal
/// ranges, which fall short. As current as the pinned Unicode version. `pub(crate)` for the
/// render-escape probe, so there is one spelling.
pub(crate) fn is_invisible_formatting_char(c: char) -> bool {
    const GENERAL_CATEGORY: CodePointMapDataBorrowed<'static, GeneralCategory> =
        CodePointMapData::<GeneralCategory>::new();
    const DEFAULT_IGNORABLE: CodePointSetDataBorrowed<'static> =
        CodePointSetData::new::<DefaultIgnorableCodePoint>();

    GENERAL_CATEGORY.get(c) == GeneralCategory::Format || DEFAULT_IGNORABLE.contains(c)
}

/// The one spelling of the identity alphabet `[A-Za-z0-9._-]`, for paths, registry keys and
/// comparison tokens. An allow-list because a deny-list of invisible characters can fall short and
/// misses homoglyphs.
/// Not for free text, which needs any script and ZWJ/ZWNJ: use [`carries_visible_content`].
pub fn is_identity_char(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'a'..='z' | '0'..='9' | '.' | '_' | '-')
}

/// The identity check: refuses `"demo\u{200b}"`, which [`carries_visible_content`] accepts. Not a
/// confusables defence (a Cyrillic `а` passes; [`is_identity_char`] stops it). Not for free text,
/// where ZWJ/ZWNJ are load-bearing.
pub fn carries_invisible_formatting(value: &str) -> bool {
    value.chars().any(is_invisible_formatting_char)
}

/// Shows invisible-class characters as `U+XXXX`, for `config.json` rows that registration refuses:
/// `"gsd-\u{202e}nur"` would read as `gsd-run` (Trojan Source, CVE-2021-42574). Display only.
pub fn display_identity(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if is_invisible_formatting_char(c) {
            out.push_str(&format!("U+{:04X}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) const ESC: char = '\u{1b}';

/// Replaces other C0 controls, `DEL` and C1.
pub(crate) const CONTROL_REPLACEMENT: char = '\u{00b7}';

pub(crate) const TAB_WIDTH: usize = 4;

/// The terminal-control class, apart from the display cap. `ESC` is stripped (no ANSI/OSC injection
/// from disk), tab expands, other C0, `DEL` and C1 become [`CONTROL_REPLACEMENT`]: C1 holds
/// one-codepoint CSI, OSC and DCS. Invisible formatting is [`display_identity`]'s job.
pub(crate) fn strip_terminal_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch == ESC {
            continue;
        }
        if ch == '\t' {
            for _ in 0..TAB_WIDTH {
                out.push(' ');
            }
        } else if (ch as u32) < 0x20 || ('\u{7f}'..='\u{9f}').contains(&ch) {
            out.push(CONTROL_REPLACEMENT);
        } else {
            out.push(ch);
        }
    }
    out
}

/// An escaped string, usable directly at render sites, unlike [`Untrusted`]. It says only that
/// controls were stripped and invisible characters escaped, not that the value is harmless
/// (homoglyphs pass).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered(String);

impl Rendered {
    /// Module-private: outside this module a `Rendered` only comes from escaping.
    fn new(escaped: String) -> Self {
        Self(escaped)
    }
}

impl std::fmt::Display for Rendered {
    /// `pad`, not `write_str`, which ignores width and alignment.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.0)
    }
}

impl AsRef<str> for Rendered {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<Rendered> for std::borrow::Cow<'static, str> {
    fn from(value: Rendered) -> Self {
        std::borrow::Cow::Owned(value.0)
    }
}

impl From<Rendered> for String {
    fn from(value: Rendered) -> Self {
        value.0
    }
}

/// The one composition of [`strip_terminal_controls`] and [`display_identity`]; neither covers the
/// other. `ui::screens::sanitize_render_line` composed with `display_identity` differs only by the
/// display cap.
pub fn render_for_terminal(value: &str) -> Rendered {
    Rendered::new(display_identity(&strip_terminal_controls(value)))
}

/// A string this build did not write, which cannot reach a terminal unescaped: no `Display`,
/// `AsRef`, `Deref`, `Borrow`, `Into<Cow>` or serde, and `Debug` prints the escaped form.
/// [`as_raw_for_logic_only`](Self::as_raw_for_logic_only) is for logic, [`shown`](Self::shown) for
/// people.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Untrusted(String);

impl Untrusted {
    /// No judgment here: hostile or legacy data must stay displayable and removable; identities are
    /// judged by [`is_identity_char`].
    pub fn from_untrusted_source(raw: String) -> Self {
        Self(raw)
    }

    /// The raw bytes, for lookups, persistence and argv elements, which nothing parses. Never
    /// interpolate them into a program string for an interpreter, even quoted: a program that needs
    /// one is reported as unsupported.
    /// `no_executable_line_under_src_hands_an_interpreter_an_interpolated_program` checks this.
    pub fn as_raw_for_logic_only(&self) -> &str {
        &self.0
    }

    /// What a human READS: both classes escaped, via [`render_for_terminal`].
    pub fn shown(&self) -> Rendered {
        render_for_terminal(&self.0)
    }
}

/// Hand-written: a derived `Debug` would leak the raw text into logs and panic messages.
impl std::fmt::Debug for Untrusted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Untrusted({:?})", self.shown().to_string())
    }
}

/// The longest project-authored string, in characters, before it is cut.
pub const MAX_TEXT_CHARS: usize = 200;

/// Cut `value` to [`MAX_TEXT_CHARS`] characters, appending one `…` when it cut.
pub fn cap_chars(value: String) -> String {
    if value.chars().count() <= MAX_TEXT_CHARS {
        return value;
    }
    let mut cut: String = value.chars().take(MAX_TEXT_CHARS).collect();
    cut.push('…');
    cut
}

pub fn cap_rendered(rendered: Rendered) -> String {
    cap_chars(String::from(rendered))
}

/// Escaped then capped, for machine-readable and plain-text output.
pub fn terminal_capped(value: &str) -> String {
    // Fast path: escaping is the identity for printable ASCII (pinned by
    // `terminal_capped_fast_path_agrees_with_the_full_pipeline`); `inbox`'s cold-run budget needs
    // it.
    if value.len() <= MAX_TEXT_CHARS && value.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return value.to_string();
    }
    cap_rendered(render_for_terminal(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_capped_fast_path_agrees_with_the_full_pipeline() {
        for byte in 0x20u8..0x7f {
            let one = (byte as char).to_string();
            for text in [
                one.clone(),
                format!("a{one}b"),
                format!(" {one} "),
                format!("{one}{one}  {one}"),
            ] {
                assert_eq!(
                    terminal_capped(&text),
                    cap_rendered(render_for_terminal(&text)),
                    "{text:?}"
                );
            }
        }
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(terminal_capped(&long).chars().count(), MAX_TEXT_CHARS + 1);
    }

    /// `write_str` would ignore `{:<20}` and collapse `list`'s columns; the unpadded assert catches
    /// a default width.
    #[test]
    fn rendered_display_honours_the_format_spec_in_both_directions() {
        let r = render_for_terminal("clean");
        assert_eq!(
            format!("{r:<20}"),
            "clean               ",
            "width/alignment must be honoured — `write_str` silently drops the spec"
        );
        assert_eq!(
            format!("{r:>8}"),
            "   clean",
            "right alignment must be honoured too, not just left"
        );
        assert_eq!(
            format!("{r}"),
            "clean",
            "with no spec the output must be exactly the escaped string, unpadded"
        );
    }

    /// A predicate refusing everything would pass the blank tests, so one visible character among
    /// invisible ones must be accepted.
    #[test]
    fn only_a_value_with_no_visible_character_is_blank() {
        for blank in crate::test_support::DEGENERATE {
            assert!(
                !carries_visible_content(blank),
                "{blank:?} carries no visible instruction and must be judged blank"
            );
        }
        for blank in ["\u{2060}", "\u{200b}\u{feff}", "\u{200f}", "\r\n"] {
            assert!(
                !carries_visible_content(blank),
                "{blank:?} carries no visible instruction and must be judged blank"
            );
        }

        for visible in [
            "x",
            " x ",
            "\u{200b}x",
            "x\u{feff}",
            "20",
            "2.1",
            "/gsd:progress",
        ] {
            assert!(
                carries_visible_content(visible),
                "{visible:?} carries a visible instruction and must be judged \
                 non-blank — a guard that refused this would be refusing on \
                 length rather than on emptiness"
            );
        }
    }

    /// `list` would show this key as `gsd-run`.
    #[test]
    fn an_invisible_character_renders_as_its_visible_code_point() {
        assert_eq!(
            display_identity("gsd-\u{202e}nur"),
            "gsd-U+202Enur",
            "a bidi override must render as a marker a reader can see — printed \
             raw, this row reads `gsd-run` and the operator acts on the wrong \
             project"
        );
        assert_eq!(
            display_identity("demo"),
            "demo",
            "and a clean alias must pass through untouched — this is a \
             legibility defence, not a transliteration"
        );
        assert_eq!(
            display_identity("d\u{e9}mo"),
            "d\u{e9}mo",
            "a legacy non-ASCII alias is VISIBLE, so it renders as itself; only \
             the invisible class is escaped"
        );
        assert_eq!(
            display_identity("a\u{200b}b\u{e0041}c"),
            "aU+200BbU+E0041c",
            "every invisible-class character is escaped, including one from \
             outside the pre-round-7 ranges"
        );
    }

    /// Sweeps every code point against `unicode-properties`, independent of `icu_properties`: a
    /// hand-written list only samples inside the class. Asserts `Cf` is inside the class, not the
    /// reverse.
    /// The floor of 150 (Unicode 15.0 has 170 `Cf`) stops an empty filter from passing; do not
    /// tighten it or add an upper bound.
    #[test]
    fn every_format_character_the_standard_names_is_inside_the_class() {
        use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

        let mut format_seen = 0_usize;
        for cp in 0_u32..=0x10_FFFF {
            let Some(c) = char::from_u32(cp) else {
                continue; // surrogate range — not a `char`
            };
            if c.general_category() != GeneralCategory::Format {
                continue;
            }
            format_seen += 1;
            assert!(
                is_invisible_formatting_char(c),
                "U+{cp:04X} is General_Category=Format per `unicode-properties` \
                 and must be inside the production class; the production class \
                 is a SUBSET of the standard's, which is the defect that \
                 survived six rounds"
            );
        }

        assert!(
            format_seen >= 150,
            "the oracle produced only {format_seen} Format characters, so this \
             sweep proved nothing — an implication over an empty set is \
             vacuously true. Unicode 15.0 assigns 170. Look at the \
             `unicode-properties` dev-dependency's `general-category` feature \
             and at this loop's iteration scope."
        );
    }

    /// `unicode-properties` lacks `Default_Ignorable_Code_Point`, so these are named members; an
    /// unlisted one goes untested.
    #[test]
    fn named_default_ignorable_members_beyond_cf_are_inside_the_class() {
        for c in [
            '\u{034f}',  // COMBINING GRAPHEME JOINER
            '\u{fe00}',  // VARIATION SELECTOR-1
            '\u{fe0f}',  // VARIATION SELECTOR-16
            '\u{e0100}', // VARIATION SELECTOR-17
            '\u{e01ef}', // VARIATION SELECTOR-256
            '\u{115f}',  // HANGUL CHOSEONG FILLER
            '\u{1160}',  // HANGUL JUNGSEONG FILLER
            '\u{3164}',  // HANGUL FILLER
            '\u{ffa0}',  // HALFWIDTH HANGUL FILLER
            '\u{17b4}',  // KHMER VOWEL INHERENT AQ
            '\u{17b5}',  // KHMER VOWEL INHERENT AA
            '\u{180b}',  // MONGOLIAN FREE VARIATION SELECTOR ONE
            '\u{180d}',  // MONGOLIAN FREE VARIATION SELECTOR THREE
        ] {
            assert!(
                is_invisible_formatting_char(c),
                "U+{:04X} is a Default_Ignorable_Code_Point and renders as \
                 nothing, so it is in the class even though it is not Cf",
                c as u32
            );
        }
    }

    /// A class that swallowed accented Latin, CJK or Arabic would refuse legitimate text, so the
    /// bound goes beyond ASCII.
    #[test]
    fn visible_characters_are_outside_the_class() {
        for cp in 0x20_u32..=0x7E {
            let c = char::from_u32(cp).expect("ASCII printable is a char");
            assert!(
                !is_invisible_formatting_char(c),
                "U+{cp:04X} ({c:?}) is an ASCII printable and must never be \
                 judged invisible"
            );
        }

        for (c, script) in [
            ('\u{e9}', "Latin e-acute"),
            ('\u{f6}', "Latin o-umlaut"),
            ('\u{65e5}', "CJK unified ideograph"),
            ('\u{d55c}', "Hangul syllable"),
            ('\u{646}', "Arabic noon"),
            ('\u{915}', "Devanagari ka"),
            ('\u{5d0}', "Hebrew alef"),
            ('\u{3b1}', "Greek alpha"),
            ('\u{439}', "Cyrillic short i"),
            ('\u{e01}', "Thai ko kai"),
        ] {
            assert!(
                !is_invisible_formatting_char(c),
                "U+{:04X} is {script} — a character a reader can see. Judging it \
                 invisible would refuse every `--goal` written in that script, \
                 which is a narrowing this plan never disclosed",
                c as u32
            );
        }
    }

    /// ZWJ and ZWNJ are load-bearing in real scripts: free text carrying them beside visible
    /// content is accepted.
    #[test]
    fn free_text_keeps_its_joiners() {
        for joined in ["ka\u{200d}ta", "x\u{200c}y", "\u{200d}x\u{200c}"] {
            assert!(
                carries_visible_content(joined),
                "{joined:?} carries visible content beside a joiner and is a \
                 legitimate goal — refusing it would break scripts in which \
                 ZWJ/ZWNJ are load-bearing"
            );
        }

        for accepted in [
            "x",
            " x ",
            "\u{200b}x",
            "x\u{feff}",
            "20",
            "2.1",
            "/gsd:progress",
        ] {
            assert!(
                carries_visible_content(accepted),
                "{accepted:?} was accepted before D-19-1 widened the class and \
                 must still be accepted; the widening is about values with \
                 NOTHING visible in them"
            );
        }
    }

    /// Accepting matters as much: every shape the tree passes through an identity seam must
    /// survive.
    #[test]
    fn only_a_value_carrying_a_character_that_renders_as_nothing_is_look_alike() {
        for carrying in [
            "demo\u{200b}",
            "de\u{200b}mo",
            "demo\u{feff}",
            "x\u{200c}y",
            "\u{200b}",
        ] {
            assert!(
                carries_invisible_formatting(carrying),
                "{carrying:?} carries a character that renders as nothing and \
                 must not be able to name an identity beside a twin that does not"
            );
        }

        for clean in [
            "demo",
            "20",
            "2.1",
            "2026-08-19T12-00-00Z-aaaa",
            " x ",
            "/gsd:progress",
        ] {
            assert!(
                !carries_invisible_formatting(clean),
                "{clean:?} carries nothing invisible; refusing it would narrow \
                 the tool rather than close the harm"
            );
        }
    }

    /// Each pair agrees under the emptiness judgment and differs under the identity one.
    #[test]
    fn the_two_judgments_agree_on_visibility_and_disagree_on_identity() {
        for (visible, look_alike) in crate::test_support::LOOK_ALIKE_PAIRS {
            assert!(
                carries_visible_content(visible) && carries_visible_content(look_alike),
                "both members of ({visible:?}, {look_alike:?}) carry visible \
                 content — the emptiness judgment cannot tell them apart, which \
                 is exactly why the identity judgment exists"
            );
            assert!(
                !carries_invisible_formatting(visible),
                "{visible:?} is the visible member and must pass the identity \
                 judgment"
            );
            assert!(
                carries_invisible_formatting(look_alike),
                "{look_alike:?} renders exactly as {visible:?} and must be \
                 refused by the identity judgment"
            );
        }
    }

    #[test]
    fn a_character_the_standard_calls_invisible_is_refused_even_outside_the_old_ranges() {
        for solely_invisible in [
            "\u{202e}",  // RIGHT-TO-LEFT OVERRIDE (Cf) — Trojan Source, CVE-2021-42574
            "\u{00ad}",  // SOFT HYPHEN (Cf)
            "\u{034f}",  // COMBINING GRAPHEME JOINER (Default_Ignorable, not Cf)
            "\u{e0041}", // TAG LATIN CAPITAL LETTER A (Cf) — the LLM smuggling carrier
            "\u{fe0f}",  // VARIATION SELECTOR-16 (Default_Ignorable, not Cf)
            "\u{13430}", // EGYPTIAN HIEROGLYPH VERTICAL JOINER (Cf)
            "\u{180e}",  // MONGOLIAN VOWEL SEPARATOR (Cf)
            "\u{fff9}",  // INTERLINEAR ANNOTATION ANCHOR (Cf)
        ] {
            assert!(
                !carries_visible_content(solely_invisible),
                "{solely_invisible:?} renders as nothing, so it carries no \
                 visible instruction — pass 7 measured this value ACCEPTED \
                 because the class was three hand-written ranges instead of \
                 the standard's own answer"
            );
        }

        for embedded in [
            "demo\u{202e}",
            "demo\u{e0041}",
            "demo\u{ad}",
            "demo\u{fe0f}",
        ] {
            assert!(
                carries_invisible_formatting(embedded),
                "{embedded:?} renders exactly as \"demo\" and must not be able \
                 to name an identity beside it"
            );
        }

        for outside in ["demo\u{202e}", "2\u{e0041}0"] {
            assert!(
                !crate::journal::is_plain_path_component(outside),
                "{outside:?} must not be able to name a run directory, envelope \
                 root, credential scope or phase token"
            );
        }
    }

    /// `str::trim` accepts every one of these.
    #[test]
    fn the_zero_width_classes_are_exactly_what_trim_cannot_see() {
        for invisible in ["\u{200b}", "\u{feff}", "\u{2060}", "\u{200e}"] {
            assert!(
                !invisible.trim().is_empty(),
                "{invisible:?} must survive `str::trim` — otherwise this test is \
                 not exercising the gap between the two judgments"
            );
            assert!(
                !carries_visible_content(invisible),
                "{invisible:?} survives `trim` and must still be refused here; \
                 pass 5 reproduced a complete run whose directory name was \
                 exactly this value"
            );
        }
    }

    /// Records an accepted gap: these render as nothing yet pass in free text; the identity
    /// alphabet refuses them. Closing it means changing [`carries_visible_content`]'s doc too.
    #[test]
    fn the_free_text_emptiness_residual_is_accepted_and_cannot_reach_an_identity() {
        for (value, what) in [
            (
                "\u{2800}",
                "BRAILLE PATTERN BLANK (So, a symbol - not a format char)",
            ),
            ("\u{e000}", "the first private-use code point (Co)"),
            (
                "\u{0378}",
                "an unassigned code point (Cn) at the pinned version",
            ),
            (
                "\u{0301}",
                "COMBINING ACUTE ACCENT (Mn), with no base character",
            ),
        ] {
            let accepted_in_free_text = carries_visible_content(value);
            let can_name_an_identity = crate::journal::is_plain_path_component(value);
            println!(
                "{what}\n  carries_visible_content   -> {accepted_in_free_text}\n  \
                 is_plain_path_component   -> {can_name_an_identity}"
            );
            assert!(
                accepted_in_free_text,
                "{value:?} ({what}) is no longer accepted in free text. That is a \
                 released-surface NARROWING and it may well be right — but \
                 `carries_visible_content`'s doc discloses this value as an \
                 accepted residual, so the disclosure has to be corrected in the \
                 same commit or the doc starts overclaiming in the other direction."
            );
            assert!(
                !can_name_an_identity,
                "{value:?} ({what}) reached an identity seam. The whole reason \
                 this residual is disclosed as ACCEPTABLE is that the finite \
                 alphabet refuses it, so a run directory, envelope root, \
                 credential scope or phase token can never carry it."
            );
        }
    }

    /// Assembled at run time from two halves so the census over `src/` does not count its own line.
    const ALPHABET_CLAUSE_HEAD: &str = "'.' |";
    const ALPHABET_CLAUSE_TAIL: &str = " '_' | '-')";

    const ALPHABET_CLAUSE_JOIN_LINES: usize = 3;

    /// A trailing `|` or an open delimiter continues the line. Joining unconditionally would join
    /// the two needle halves into a false hit.
    fn continues_onto_the_next_line(logical: &str) -> bool {
        let trimmed = logical.trim_end();
        if trimmed.ends_with('|') {
            return true;
        }
        let opened = trimmed.matches('(').count();
        let closed = trimmed.matches(')').count();
        opened > closed
    }

    /// The sorted, deduplicated bare `'X'` literals of a line (range endpoints excluded), so
    /// reordered or re-spaced copies of the alphabet still match. Equality, not containment, keeps
    /// the branch-name set (with `'/'`) out; a line with extra literals is missed.
    fn bare_char_literal_atoms(line: &str) -> Vec<char> {
        let compact: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
        let mut atoms = Vec::new();
        let mut index = 0;
        while index < compact.len() {
            if compact[index] != '\'' {
                index += 1;
                continue;
            }
            // Escapes, lifetimes and unterminated quotes are stepped over.
            if index + 2 < compact.len() && compact[index + 2] == '\'' {
                let preceded_by_range = index >= 3
                    && compact[index - 3] == '.'
                    && compact[index - 2] == '.'
                    && compact[index - 1] == '=';
                let followed_by_range = index + 6 <= compact.len()
                    && compact[index + 3] == '.'
                    && compact[index + 4] == '.'
                    && compact[index + 5] == '=';
                if !preceded_by_range && !followed_by_range {
                    atoms.push(compact[index + 1]);
                }
                index += 3;
                continue;
            }
            index += 1;
        }
        atoms.sort_unstable();
        atoms.dedup();
        atoms
    }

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

    /// A second spelling of the identity clause could drift at a security boundary. Arm order and
    /// wrapping are normalized; other constructions (ranges, `is_ascii_*`) go unseen.
    #[test]
    fn exactly_one_executable_spelling_of_the_identity_alphabet_exists_under_src() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(&base.join("src"), &base, &mut files);
        assert!(
            !files.is_empty(),
            "the census walked src/ and found no Rust source at all, so a clean \
             result here would be a walk that never looked"
        );
        files.sort_by(|a, b| a.0.cmp(&b.0));

        // Assembled at run time: neither half alone has the full atom set, so this source is no
        // hit.
        let needle = format!("{ALPHABET_CLAUSE_HEAD}{ALPHABET_CLAUSE_TAIL}");
        let wanted = bare_char_literal_atoms(&needle);
        assert_eq!(
            wanted.len(),
            3,
            "the identity alphabet's punctuation arms are three atoms; the \
             assembled needle {needle:?} normalised to {wanted:?}, so the halves \
             have drifted and this census is now looking for the wrong thing"
        );

        let mut sites: Vec<String> = Vec::new();
        for (path, lines) in &files {
            for (index, (number, line)) in lines.iter().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                let atoms = bare_char_literal_atoms(line);
                if atoms == wanted {
                    sites.push(format!("{path}:{number}"));
                    continue;
                }
                // Join only from a non-empty proper subset of the clause (a wrapped alternation),
                // so a match is never counted twice.
                if atoms.is_empty() || !atoms.iter().all(|atom| wanted.contains(atom)) {
                    continue;
                }
                let mut logical = line.to_string();
                let mut taken = 1;
                let mut ahead = index;
                while taken < ALPHABET_CLAUSE_JOIN_LINES
                    && ahead + 1 < lines.len()
                    && continues_onto_the_next_line(&logical)
                {
                    ahead += 1;
                    let next = lines[ahead].1.trim();
                    if next.is_empty() {
                        break;
                    }
                    taken += 1;
                    if next.starts_with("//") {
                        continue;
                    }
                    logical.push(' ');
                    logical.push_str(next);
                    if bare_char_literal_atoms(&logical) == wanted {
                        sites.push(format!("{path}:{number}"));
                        break;
                    }
                }
            }
        }

        assert_eq!(
            sites.len(),
            1,
            "the identity alphabet's character clause is spelled {} times in \
             executable lines under src/, and `is_identity_char`'s doc claims to \
             be THE one spelling. Sites: {sites:?}. A second spelling is a \
             boundary that can stop agreeing with the boundary: WR-03 measured \
             exactly that, in the since-deleted (Phase 31) `envelope::advisory::is_plain_component`, gating \
             the GitHub owner/repo segments that are interpolated into a request \
             path. The repair is DELEGATION to `crate::text::is_identity_char`, \
             not a softening of the claim.",
            sites.len()
        );
        assert_eq!(
            sites[0].split(':').next(),
            Some("src/text.rs"),
            "the one surviving spelling must be `is_identity_char`'s own, in this \
             module; found it at {}. A single spelling that lives somewhere else \
             is still one spelling, but it is no longer the one the doc claims.",
            sites[0]
        );
    }

    /// Fixtures are split into one-atom constants, or the census would count them.
    const ATOM_DOT: &str = "'.'";
    const ATOM_UNDERSCORE: &str = "'_'";
    const ATOM_DASH: &str = "'-'";

    #[test]
    fn the_alphabet_needle_survives_a_reorder_and_a_respacing() {
        let identity_atoms =
            bare_char_literal_atoms(&format!("{ALPHABET_CLAUSE_HEAD}{ALPHABET_CLAUSE_TAIL}"));
        let expected = {
            let mut atoms: Vec<char> = [ATOM_DOT, ATOM_UNDERSCORE, ATOM_DASH]
                .iter()
                .flat_map(|fragment| bare_char_literal_atoms(fragment))
                .collect();
            atoms.sort_unstable();
            atoms.dedup();
            atoms
        };
        assert_eq!(
            identity_atoms, expected,
            "the assembled needle must normalise to the three punctuation atoms"
        );

        let (dot, underscore, dash) = (ATOM_DOT, ATOM_UNDERSCORE, ATOM_DASH);
        for equivalent in [
            format!(
                "matches!(c, 'A'..='Z' | 'a'..='z' | '0'..='9' | {dot} | {underscore} | {dash})"
            ),
            format!("c.is_ascii_alphanumeric() || matches!(c, {dot} | {underscore} | {dash})"),
            format!("matches!(c, {dash} | {underscore} | {dot})"),
            format!("matches!(c,{dot}|{underscore}|{dash})"),
            format!("matches!(  c ,  {dot}  |  {underscore}  |  {dash}  )"),
            format!("matches!(c, '0'..='9' | {dash} | {dot} | {underscore})"),
        ] {
            assert_eq!(
                bare_char_literal_atoms(&equivalent),
                identity_atoms,
                "{equivalent:?} spells the identity alphabet's punctuation set \
                 and must normalise to the same atoms. A census that depends on \
                 the order the author typed the arms in is a census whose power \
                 is a coin flip."
            );
        }

        // Range endpoints are not atoms; otherwise nothing would compare equal.
        assert_eq!(
            bare_char_literal_atoms("matches!(c, 'A'..='Z')"),
            Vec::<char>::new(),
            "a `..=` range contributes no bare atoms"
        );
    }

    /// A set that also admits `'/'` (a branch name, not an identity) must not be counted.
    #[test]
    fn the_normalized_needle_still_excludes_the_branch_name_set() {
        let identity_atoms =
            bare_char_literal_atoms(&format!("{ALPHABET_CLAUSE_HEAD}{ALPHABET_CLAUSE_TAIL}"));

        // Assembled from fragments so this line is not a census hit.
        let (dot, underscore, dash) = (ATOM_DOT, ATOM_UNDERSCORE, ATOM_DASH);
        let branch_line = format!(
            "            .all(|c| c.is_ascii_alphanumeric() || matches!(c, {dot} | {underscore} | {dash} | '/'))"
        );
        let branch_atoms = bare_char_literal_atoms(&branch_line);
        assert_eq!(
            branch_atoms.len(),
            identity_atoms.len() + 1,
            "the branch-name set is the identity alphabet's punctuation PLUS the \
             path separator; normalised to {branch_atoms:?}"
        );
        assert!(
            branch_atoms.contains(&'/'),
            "the extra atom must be the path separator, got {branch_atoms:?}"
        );
        assert_ne!(
            branch_atoms, identity_atoms,
            "`default_branch_of`'s set admits `'/'` and is a different question \
             from the identity alphabet. If the census started counting it, the \
             normalisation has begun over-matching and the equality on a count \
             would go red for a line that is correct — which sends the reader to \
             delegate a boundary that must not be collapsed."
        );

        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(&base.join("src"), &base, &mut files);
        let mut counted: Vec<String> = Vec::new();
        for (path, lines) in &files {
            for (number, line) in lines {
                if !line.trim_start().starts_with("//")
                    && bare_char_literal_atoms(line) == identity_atoms
                {
                    counted.push(format!("{path}:{number}"));
                }
            }
        }
        assert!(
            !counted.iter().any(|site| site.contains("advisory.rs")),
            "the census counted a line in `envelope/advisory.rs`. Phase 31 deleted that \
             file, so this holds vacuously today; it stays as a tripwire against the \
             file (and its branch-name set, which must stay excluded) reappearing. \
             Counted: {counted:?}"
        );
    }

    /// Interpreter names lacking their last letter, so the census over `src/` does not report
    /// itself; a middle split would leave `"sh"` here.
    const INTERPRETER_STEMS: [&str; 8] = ["s", "bas", "zs", "das", "ks", "fis", "cs", "tcs"];
    const INTERPRETER_STEM_TAIL: &str = "h";

    /// Larger than [`ALPHABET_CLAUSE_JOIN_LINES`]: a `.args([..])` block spans many lines.
    const INTERPRETER_JOIN_LINES: usize = 16;

    fn interpreter_binary_names() -> Vec<String> {
        INTERPRETER_STEMS
            .iter()
            .map(|stem| format!("{stem}{INTERPRETER_STEM_TAIL}"))
            .collect()
    }

    /// Only a quoted name or last path segment counts, so `shown` or a variable `dash` does not.
    fn names_an_interpreter(logical: &str) -> bool {
        interpreter_binary_names().iter().any(|name| {
            logical.contains(&format!("\"{name}\"")) || logical.contains(&format!("/{name}\""))
        })
    }

    /// True for [`INTERPOLATION_MARKERS`] only; strings built otherwise (`concat!`, `join`, owned
    /// `+`) are missed. Deliberately not widened: false positives get a census disabled.
    fn interpolates_into_a_string(logical: &str) -> bool {
        INTERPOLATION_MARKERS
            .iter()
            .any(|marker| logical.contains(marker))
    }

    /// Shared with the boundary control's fixture.
    const INTERPOLATION_MARKERS: [&str; 5] = ["format!", "write!", "writeln!", "+ &", "push_str(&"];

    /// Deliberately follows no method chain: it would report a fixed program that only takes an
    /// interpolated argument later in the chain. Sites split that way are missed.
    fn has_an_unclosed_delimiter(logical: &str) -> bool {
        logical.matches('(').count() > logical.matches(')').count()
            || logical.matches('[').count() > logical.matches(']').count()
    }

    /// `path:line` of each site; shared with the planted-defect control.
    fn interpreter_program_sites(root: &std::path::Path) -> Vec<String> {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        collect_rs(root, &base, &mut files);
        files.sort_by(|a, b| a.0.cmp(&b.0));

        let mut sites = Vec::new();
        for (path, lines) in &files {
            sites.extend(interpreter_sites_in(path, lines));
        }
        sites
    }

    /// Takes numbered lines so the boundary control drives the same walk from memory.
    fn interpreter_sites_in(path: &str, lines: &[(usize, String)]) -> Vec<String> {
        let mut sites = Vec::new();
        for (index, (number, line)) in lines.iter().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            let mut logical = line.to_string();
            let mut ahead = index;
            let mut taken = 1;
            loop {
                if names_an_interpreter(&logical) && interpolates_into_a_string(&logical) {
                    sites.push(format!("{path}:{number}"));
                    break;
                }
                if taken >= INTERPRETER_JOIN_LINES
                    || ahead + 1 >= lines.len()
                    || !has_an_unclosed_delimiter(&logical)
                {
                    break;
                }
                ahead += 1;
                let next = lines[ahead].1.trim();
                if next.starts_with("//") {
                    continue;
                }
                // Only executable lines spend the join budget, or comment lines would silence the
                // census.
                taken += 1;
                logical.push(' ');
                logical.push_str(next);
            }
        }
        sites
    }

    /// Sees only a quoted interpreter name plus an [`INTERPOLATION_MARKERS`] hit within
    /// [`INTERPRETER_JOIN_LINES`] joined executable lines.
    /// Misses variables, method chains, earlier statements and `concat!`/`join`/`+`.
    #[test]
    fn no_executable_line_under_src_hands_an_interpreter_an_interpolated_program() {
        let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut probe = Vec::new();
        collect_rs(&base.join("src"), &base, &mut probe);
        assert!(
            !probe.is_empty(),
            "the census walked src/ and found no Rust source at all, so a clean \
             result here would be a walk that never looked"
        );

        let sites = interpreter_program_sites(&base.join("src"));
        assert_eq!(
            sites.len(),
            0,
            "{} executable line(s) under src/ hand a command interpreter a \
             program string with a value interpolated into it. Sites: \
             {sites:?}. Every metacharacter of that value is a candidate token \
             there — a quote, a semicolon, a backtick, a dollar-parenthesis or \
             a newline is CODE. The repair is to delete the interpreter: build \
             an argv vector and let `execve` receive the bytes unparsed. \
             Quoting for the interpreter is the weaker answer and \
             `Untrusted::as_raw_for_logic_only`'s doc says why.",
            sites.len()
        );
    }

    /// Split so no line of this module spells a quoted command flag.
    const FIXTURE_FLAG_STEMS: [&str; 2] = ["e", "c"];

    /// Split so `tests/spawn_seam_guard.rs` does not count `src/text.rs` as a spawn site.
    const FIXTURE_SPAWN_HEAD: &str = "std::process::Comman";
    const FIXTURE_SPAWN_TAIL: &str = "d::new(&term)";

    /// A `.args([..])` block with `comments` comment lines and `filler` code lines before the
    /// interpolation, assembled at run time so it is no census hit. The reported line is the
    /// second, `.args([`.
    fn cr01_fixture(comments: usize, filler: usize) -> Vec<(usize, String)> {
        let name = interpreter_binary_names()[0].clone();
        let quote = '"';
        let mut lines: Vec<String> = vec![
            format!("match {FIXTURE_SPAWN_HEAD}{FIXTURE_SPAWN_TAIL}"),
            ".args([".to_string(),
            format!("{quote}-{}{quote},", FIXTURE_FLAG_STEMS[0]),
            format!("{quote}{name}{quote},"),
            format!("{quote}-{}{quote},", FIXTURE_FLAG_STEMS[1]),
        ];
        for index in 0..filler {
            lines.push(format!("{quote}filler-{index}{quote},"));
        }
        for index in 0..comments {
            lines.push(format!("// a spacer comment, number {index}"));
        }
        lines.push(format!(
            "&{}({quote}{{prefix}} {{value}}{quote}),",
            INTERPOLATION_MARKERS[0]
        ));
        lines.push("])".to_string());
        lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| (index + 1, line))
            .collect()
    }

    #[test]
    fn the_interpreter_join_budget_is_spent_on_executable_lines_not_on_comments() {
        // The `.args([` line, exec flag, interpreter and command flag spend 4 of the 16 joined
        // lines and the interpolation one more: 11 filler lines are reported, 12 are not.
        const LAST_REPORTED_FILLER: usize = 11;
        const FIRST_MISSED_FILLER: usize = 12;
        assert_eq!(
            FIRST_MISSED_FILLER,
            LAST_REPORTED_FILLER + 1,
            "the two sides of the boundary must be adjacent, or this is not a \
             boundary test"
        );
        assert_eq!(
            FIRST_MISSED_FILLER,
            INTERPRETER_JOIN_LINES - 4,
            "the executable window must follow from INTERPRETER_JOIN_LINES = \
             {INTERPRETER_JOIN_LINES} and the fixture's four lines of prefix \
             budget. If this fails the constant moved, the census's reach moved \
             with it, and the claim on the census must be re-measured and \
             re-disclosed rather than this number edited."
        );

        for filler in [0usize, 5, 9, 10, LAST_REPORTED_FILLER] {
            let sites = interpreter_sites_in("fixture.rs", &cr01_fixture(0, filler));
            assert!(
                !sites.is_empty(),
                "the census MISSED the CR-01 shape at {filler} executable \
                 filler line(s), inside the documented window of \
                 {LAST_REPORTED_FILLER}"
            );
        }
        for filler in [FIRST_MISSED_FILLER, 13, 16, 20] {
            let sites = interpreter_sites_in("fixture.rs", &cr01_fixture(0, filler));
            assert!(
                sites.is_empty(),
                "the census REPORTED the CR-01 shape at {filler} executable \
                 filler line(s), beyond the documented window of \
                 {LAST_REPORTED_FILLER}. The window widened; the claim on the \
                 census now understates its reach and must be re-disclosed. \
                 Sites: {sites:?}"
            );
        }

        for comments in [0usize, 4, 10, 11, 12, 13, 20, 40, 100] {
            let sites = interpreter_sites_in("fixture.rs", &cr01_fixture(comments, 0));
            assert!(
                !sites.is_empty(),
                "the census MISSED the CR-01 shape with {comments} comment \
                 line(s) between the interpreter name and the interpolation. A \
                 comment cannot carry a call, so it must not spend the join \
                 budget: `taken += 1` has to run AFTER the comment `continue`, \
                 not before it."
            );
        }

        let reported = interpreter_sites_in("fixture.rs", &cr01_fixture(100, 0));
        assert_eq!(
            reported,
            vec!["fixture.rs:2".to_string()],
            "the join begins at the `.args([` line, whose delimiters are the \
             ones left open; the `match` opener is balanced and joins nothing"
        );
    }

    /// The census must not report `src/text.rs`; the second assert proves the needle is still real.
    #[test]
    fn the_interpreter_census_does_not_report_the_module_that_builds_its_needle() {
        let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/text.rs");
        let text = std::fs::read_to_string(&own).expect("this module's own source");
        let lines: Vec<(usize, String)> = (1..).zip(text.lines().map(str::to_string)).collect();
        assert!(!lines.is_empty(), "nothing to scan in {own:?}");
        let sites = interpreter_sites_in("src/text.rs", &lines);
        assert!(
            sites.is_empty(),
            "the census reported its own module at {sites:?}. The needle must \
             be assembled at runtime from halves that are meaningless apart, or \
             the census counts itself and every real hit is buried in noise."
        );

        let names = interpreter_binary_names();
        assert_eq!(
            names.len(),
            INTERPRETER_STEMS.len(),
            "every stem must assemble to a name"
        );
        assert!(
            names.iter().all(|name| name.len() >= 2
                && name.ends_with(INTERPRETER_STEM_TAIL)
                && !INTERPRETER_STEMS.contains(&name.as_str())),
            "the assembled names {names:?} must differ from the stems that \
             build them; if a stem already equalled its name, that stem's own \
             line would spell an interpreter and the anti-self-match property \
             above would be an accident rather than a construction"
        );
    }

    /// A fixed program on a real interpreter is not the defect: the census must not ban a word.
    #[test]
    fn the_interpreter_census_does_not_report_a_fixed_non_interpolated_invocation() {
        // Assembled at run time, the spawn constructor split too, so neither this census nor
        // `tests/spawn_seam_guard.rs` reports the fixture.
        let interpreter = interpreter_binary_names()[0].clone();
        let quoted = format!("\"/bin/{interpreter}\"");
        let spawn = format!("Comm{}::new(", "and");

        let fixed = format!("let c = {spawn}{quoted}).args([\"-c\", \"sleep 300; :\"]);");
        assert!(
            names_an_interpreter(&fixed),
            "the fixture {fixed:?} must NAME an interpreter, or the arm below \
             passes because the fixture is inert rather than because the census \
             is precise"
        );
        assert!(
            !interpolates_into_a_string(&fixed),
            "the fixture {fixed:?} interpolates, so it is the wrong fixture for \
             the non-ban arm"
        );

        // Without this, a predicate always answering `false` would pass.
        let hostile = format!("let c = {spawn}{quoted}).args([\"-c\", &format!(\"echo {{v}}\")]);");
        assert!(
            names_an_interpreter(&hostile) && interpolates_into_a_string(&hostile),
            "the hostile twin {hostile:?} must satisfy BOTH halves, or the \
             census cannot see the defect it exists for"
        );
    }

    /// Whether a concrete type implements a trait, by autoref specialization. The second `&` in
    /// `(&&Wrap(v))` is load-bearing and the call site must be monomorphic (hence macros), or the
    /// answer is always `false`. Impls behind a feature the test build lacks are not seen.
    mod trait_probe {
        pub struct Wrap<T>(pub T);

        pub trait DisplayYes {
            fn implements_display(&self) -> bool;
        }
        impl<T: std::fmt::Display> DisplayYes for &Wrap<T> {
            fn implements_display(&self) -> bool {
                true
            }
        }
        pub trait DisplayNo {
            fn implements_display(&self) -> bool;
        }
        impl<T> DisplayNo for Wrap<T> {
            fn implements_display(&self) -> bool {
                false
            }
        }

        pub trait AsRefStrYes {
            fn implements_as_ref_str(&self) -> bool;
        }
        impl<T: AsRef<str>> AsRefStrYes for &Wrap<T> {
            fn implements_as_ref_str(&self) -> bool {
                true
            }
        }
        pub trait AsRefStrNo {
            fn implements_as_ref_str(&self) -> bool;
        }
        impl<T> AsRefStrNo for Wrap<T> {
            fn implements_as_ref_str(&self) -> bool {
                false
            }
        }

        pub trait IntoCowYes {
            fn implements_into_cow_str(&self) -> bool;
        }
        impl<T: Into<std::borrow::Cow<'static, str>>> IntoCowYes for &Wrap<T> {
            fn implements_into_cow_str(&self) -> bool {
                true
            }
        }
        pub trait IntoCowNo {
            fn implements_into_cow_str(&self) -> bool;
        }
        impl<T> IntoCowNo for Wrap<T> {
            fn implements_into_cow_str(&self) -> bool {
                false
            }
        }

        pub trait DerefStrYes {
            fn implements_deref_str(&self) -> bool;
        }
        impl<T: std::ops::Deref<Target = str>> DerefStrYes for &Wrap<T> {
            fn implements_deref_str(&self) -> bool {
                true
            }
        }
        pub trait DerefStrNo {
            fn implements_deref_str(&self) -> bool;
        }
        impl<T> DerefStrNo for Wrap<T> {
            fn implements_deref_str(&self) -> bool {
                false
            }
        }

        pub trait BorrowStrYes {
            fn implements_borrow_str(&self) -> bool;
        }
        impl<T: std::borrow::Borrow<str>> BorrowStrYes for &Wrap<T> {
            fn implements_borrow_str(&self) -> bool {
                true
            }
        }
        pub trait BorrowStrNo {
            fn implements_borrow_str(&self) -> bool;
        }
        impl<T> BorrowStrNo for Wrap<T> {
            fn implements_borrow_str(&self) -> bool {
                false
            }
        }

        pub trait SerializeYes {
            fn implements_serialize(&self) -> bool;
        }
        impl<T: serde::Serialize> SerializeYes for &Wrap<T> {
            fn implements_serialize(&self) -> bool {
                true
            }
        }
        pub trait SerializeNo {
            fn implements_serialize(&self) -> bool;
        }
        impl<T> SerializeNo for Wrap<T> {
            fn implements_serialize(&self) -> bool {
                false
            }
        }
    }

    macro_rules! implements_display {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{DisplayNo, DisplayYes, Wrap};
            (&&Wrap($value)).implements_display()
        }};
    }

    macro_rules! implements_as_ref_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{AsRefStrNo, AsRefStrYes, Wrap};
            (&&Wrap($value)).implements_as_ref_str()
        }};
    }

    macro_rules! implements_into_cow_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{IntoCowNo, IntoCowYes, Wrap};
            (&&Wrap($value)).implements_into_cow_str()
        }};
    }

    macro_rules! implements_deref_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{DerefStrNo, DerefStrYes, Wrap};
            (&&Wrap($value)).implements_deref_str()
        }};
    }

    macro_rules! implements_borrow_str {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{BorrowStrNo, BorrowStrYes, Wrap};
            (&&Wrap($value)).implements_borrow_str()
        }};
    }

    macro_rules! implements_serialize {
        ($value:expr) => {{
            #[allow(unused_imports)]
            use $crate::text::tests::trait_probe::{SerializeNo, SerializeYes, Wrap};
            (&&Wrap($value)).implements_serialize()
        }};
    }

    /// The `String` arms are the control: a broken probe answers `false` to everything.
    /// `Deref` matters most: auto-deref would restore the raw path at every call site with no diff.
    #[test]
    fn an_untrusted_carrier_implements_none_of_the_string_conversions() {
        let carrier = || Untrusted::from_untrusted_source("demo".to_string());

        assert!(
            !implements_display!(carrier()),
            "`Untrusted` implements `Display`. The whole mechanism is that a \
             carrier cannot be interpolated: with `Display` present, \
             `format!(\"{{}}\", untrusted)` and `Span::raw(untrusted.to_string())` \
             compile again at every site in the tree, and the compiler stops \
             naming the consumers. Remove the impl; if a human needs to read the \
             value, that is `shown()`."
        );
        assert!(
            !implements_as_ref_str!(carrier()),
            "`Untrusted` implements `AsRef<str>`. A carrier that can be coerced \
             to `&str` can be handed to any sink that takes one, which is the \
             raw path restored everywhere at once and invisible in a diff. \
             Remove the impl; the raw path is `as_raw_for_logic_only()` and it \
             is meant to be conspicuous."
        );
        assert!(
            !implements_into_cow_str!(carrier()),
            "`Untrusted` implements `Into<Cow<'static, str>>`. That is precisely \
             the bound `Span::raw` and `Span::styled` take, so the carrier could \
             be handed straight to a ratatui sink and the retype would gate \
             nothing at all."
        );
        assert!(
            !implements_deref_str!(carrier()),
            "`Untrusted` implements `Deref<Target = str>`. This is the one that \
             silently rewrites code that is ALREADY WRITTEN: auto-deref \
             restores the raw path at every existing call site in the tree at \
             once, with no diff at any of them and every test in this \
             repository still green. Remove the impl; the raw path is \
             `as_raw_for_logic_only()` and it is meant to be conspicuous."
        );
        assert!(
            !implements_borrow_str!(carrier()),
            "`Untrusted` implements `Borrow<str>`. A carrier that borrows as \
             `&str` is usable as a `&str` map key and can be handed to any sink \
             that takes one — the same hole as `AsRef<str>`, through a second \
             door."
        );
        assert!(
            !implements_serialize!(carrier()),
            "`Untrusted` implements `serde::Serialize`. Persistence must go \
             through `as_raw_for_logic_only()`, which is a choice a reviewer \
             sees in a diff; a derived `Serialize` writes the raw bytes to disk \
             from any struct that happens to contain one, invisibly."
        );

        // Presences, so a broken probe cannot pass.
        assert!(
            implements_display!(String::from("demo")),
            "`String` implements `Display` and the probe said otherwise, so the \
             probe is broken and every absence asserted above proved nothing"
        );
        assert!(
            implements_as_ref_str!(String::from("demo")),
            "`String` implements `AsRef<str>` and the probe said otherwise, so \
             the probe is broken"
        );
        assert!(
            implements_into_cow_str!(String::from("demo")),
            "`String` implements `Into<Cow<'static, str>>` and the probe said \
             otherwise, so the probe is broken"
        );
        assert!(
            implements_deref_str!(String::from("demo")),
            "`String` implements `Deref<Target = str>` and the probe said \
             otherwise, so the probe is broken and the absence asserted above \
             proved nothing"
        );
        assert!(
            implements_borrow_str!(String::from("demo")),
            "`String` implements `Borrow<str>` and the probe said otherwise, so \
             the probe is broken"
        );
        assert!(
            implements_serialize!(String::from("demo")),
            "`String` implements `serde::Serialize` and the probe said \
             otherwise, so the probe is broken"
        );

        assert!(
            implements_display!(render_for_terminal("demo")),
            "`Rendered` must implement `Display`, or `format!(\"{{}}\", \
             v.shown())` stops compiling and the escaped path stops being the \
             short one — which is the entire reason the raw path is a \
             deliberate choice rather than the convenient default"
        );
        assert!(
            implements_into_cow_str!(render_for_terminal("demo")),
            "`Rendered` must implement `Into<Cow<'static, str>>`, or \
             `Span::raw(v.shown())` stops compiling and every render site grows \
             a `.to_string()` — friction on the SAFE path is how a rule stops \
             being followed"
        );
    }

    /// `{:?}` is a render surface: structs holding an [`Untrusted`] derive `Debug`. The clean
    /// member must come out verbatim, or an empty `Debug` would pass.
    #[test]
    fn a_carrier_debug_never_carries_an_invisible_character() {
        let corpus_is_actually_hostile = crate::test_support::LOOK_ALIKE_PAIRS
            .iter()
            .any(|(_, hostile)| display_identity(hostile) != *hostile);
        assert!(
            corpus_is_actually_hostile,
            "no member of LOOK_ALIKE_PAIRS is changed by `display_identity`, so \
             every assertion below would hold for a `Debug` that did nothing at \
             all. The corpus, not this test, is what needs fixing."
        );

        for (clean, hostile) in crate::test_support::LOOK_ALIKE_PAIRS {
            let carrier = Untrusted::from_untrusted_source(hostile.to_string());
            let debugged = format!("{carrier:?}");

            assert!(
                !debugged.chars().any(is_invisible_formatting_char),
                "`{{:?}}` on a carrier holding {hostile:?} produced \
                 {debugged:?}, which still carries an invisible-class \
                 character. `#[derive(Debug)]` is how this hole gets re-opened; \
                 the impl must print `shown()`."
            );
            assert!(
                debugged.contains(&display_identity(hostile)),
                "`{{:?}}` on a carrier holding {hostile:?} must contain the \
                 `U+`-escaped spelling {:?}, got {debugged:?}. Carrying nothing \
                 invisible is satisfied by printing nothing at all, so the \
                 escaped form has to be there too.",
                display_identity(hostile)
            );

            let clean_carrier = Untrusted::from_untrusted_source(clean.to_string());
            let clean_debugged = format!("{clean_carrier:?}");
            assert!(
                clean_debugged.contains(clean),
                "`{{:?}}` on a carrier holding the CLEAN member {clean:?} must \
                 show it verbatim, got {clean_debugged:?}. This is the arrival \
                 arm: without it the assertions above would hold for a `Debug` \
                 that printed the empty string."
            );
        }
    }

    #[test]
    fn cap_cuts_a_long_value_and_leaves_a_short_one_alone() {
        let long = cap_chars("y".repeat(500));
        assert_eq!(long.chars().count(), MAX_TEXT_CHARS + 1);
        assert!(long.ends_with('\u{2026}'));
        assert_eq!(cap_chars("short".to_string()), "short");
        assert_eq!(
            cap_chars("z".repeat(MAX_TEXT_CHARS)).chars().count(),
            MAX_TEXT_CHARS
        );
    }
}
