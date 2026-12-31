//! Fixtures shared by unit and integration tests, so no test keeps a partial copy. Not
//! `#[cfg(test)]`: the crates under `tests/` could not see it.

/// Payloads that carry no instruction, listed once for every seam's test. Named fixtures only: the
/// class is proven by `text::tests::every_format_character_the_standard_names_is_inside_the_class`.
/// The last four (`U+202E`, `U+00AD`, `U+E0041`, `U+FE0F`) lie outside the plain zero-width ranges.
pub const DEGENERATE: [&str; 10] = [
    "",
    "   ",
    "\t",
    "\n  \n",
    "\u{200b}",
    "\u{feff}",
    "\u{202e}",
    "\u{00ad}",
    "\u{e0041}",
    "\u{fe0f}",
];

/// Pairs that render identically: `.0` must be accepted as an identity, `.1` refused. Index 6
/// carries two different invisible characters, so a test cannot build its expectation by
/// concatenation.
/// Append only: `ui::screens::render_escape_guard` addresses pairs by index.
pub const LOOK_ALIKE_PAIRS: [(&str, &str); 7] = [
    ("demo", "demo\u{200b}"),
    ("abc", "a\u{200b}bc"),
    ("x", "x\u{feff}"),
    ("demo", "demo\u{202e}"),
    ("demo", "demo\u{e0041}"),
    ("run", "r\u{00ad}un"),
    ("demo", "d\u{200b}emo\u{00ad}"),
];
