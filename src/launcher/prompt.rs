//! The master prompt, compiled in from `assets/MASTER-PROMPT.md`, so a release carries what its
//! tests checked. A run never records a version it did not use: an override is recorded as
//! `custom:<hash>`.

use std::borrow::Cow;

use sha2::{Digest, Sha256};

/// Must equal the version in line 1 of the asset.
pub const DRIVER_PROMPT_VERSION: &str = "driver-prompt/1.0.0";

/// Placeholders unfilled.
pub const MASTER_PROMPT: &str = include_str!("assets/MASTER-PROMPT.md");

/// Opens the stop-rule precedence block, which the DIRECTION template copies byte for byte.
pub const STOP_RULES_BEGIN: &str = "<!-- stop-rules:begin -->";

pub const STOP_RULES_END: &str = "<!-- stop-rules:end -->";

const HEADER_PREFIX: &str = "<!-- ";

/// Inclusive. `None` when a marker is missing, reversed or the begin occurs twice: an ambiguous
/// block is never guessed at.
pub fn stop_rules_block(text: &str) -> Option<&str> {
    let begin = text.find(STOP_RULES_BEGIN)?;
    if text[begin + STOP_RULES_BEGIN.len()..].contains(STOP_RULES_BEGIN) {
        return None;
    }
    let end_rel = text[begin..].find(STOP_RULES_END)?;
    Some(&text[begin..begin + end_rel + STOP_RULES_END.len()])
}

/// Only line 1 is read (`<!-- driver-prompt/X.Y.Z ...`).
pub fn header_version(text: &str) -> Option<&str> {
    let first = text.lines().next()?;
    let rest = first.strip_prefix(HEADER_PREFIX)?;
    let token = rest.split_whitespace().next()?;
    token.starts_with("driver-prompt/").then_some(token)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPrompt {
    /// Placeholders unfilled (render with `sandbox::render_prompt`).
    pub template: Cow<'static, str>,
    /// `driver-prompt/X.Y.Z` for the embedded prompt, `custom:<hash8>` otherwise.
    pub version: String,
}

pub fn embedded() -> ResolvedPrompt {
    ResolvedPrompt {
        template: Cow::Borrowed(MASTER_PROMPT),
        version: DRIVER_PROMPT_VERSION.to_string(),
    }
}

pub fn custom(template: String) -> ResolvedPrompt {
    let version = custom_version(template.as_bytes());
    ResolvedPrompt {
        template: Cow::Owned(template),
        version,
    }
}

/// `custom:` plus eight hex digits of `sha256(bytes)`.
pub fn custom_version(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let hex: String = digest.iter().take(4).map(|b| format!("{b:02x}")).collect();
    format!("custom:{hex}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_version_matches_the_known_sha256_vectors() {
        assert_eq!(custom_version(b""), "custom:e3b0c442");
        assert_eq!(custom_version(b"abc"), "custom:ba7816bf");
    }

    #[test]
    fn custom_wraps_the_template_with_its_hash() {
        let resolved = custom("abc".to_string());
        assert_eq!(resolved.template, "abc");
        assert_eq!(resolved.version, "custom:ba7816bf");
    }

    #[test]
    fn embedded_pairs_the_asset_with_the_shipped_version() {
        let resolved = embedded();
        assert_eq!(resolved.template, MASTER_PROMPT);
        assert_eq!(resolved.version, DRIVER_PROMPT_VERSION);
    }

    #[test]
    fn the_asset_header_names_the_shipped_version() {
        assert_eq!(header_version(MASTER_PROMPT), Some(DRIVER_PROMPT_VERSION));
    }

    #[test]
    fn header_version_reads_only_line_one() {
        assert_eq!(
            header_version("<!-- driver-prompt/2.3.4 more\nbody"),
            Some("driver-prompt/2.3.4")
        );
        assert_eq!(header_version("# title\n<!-- driver-prompt/1.0.0"), None);
        assert_eq!(header_version("<!-- something else"), None);
        assert_eq!(header_version(""), None);
    }

    #[test]
    fn stop_rules_block_is_inclusive_of_both_markers() {
        let text = format!("before\n{STOP_RULES_BEGIN}\n1. a\n{STOP_RULES_END}\nafter");
        assert_eq!(
            stop_rules_block(&text),
            Some("<!-- stop-rules:begin -->\n1. a\n<!-- stop-rules:end -->")
        );
    }

    #[test]
    fn stop_rules_block_is_none_for_a_missing_end() {
        let text = format!("{STOP_RULES_BEGIN}\n1. a\n");
        assert_eq!(stop_rules_block(&text), None);
    }

    #[test]
    fn stop_rules_block_is_none_for_an_end_before_the_begin() {
        let text = format!("{STOP_RULES_END}\n1. a\n{STOP_RULES_BEGIN}\n");
        assert_eq!(stop_rules_block(&text), None);
    }

    #[test]
    fn stop_rules_block_is_none_for_a_doubled_begin() {
        let text = format!("{STOP_RULES_BEGIN}\n{STOP_RULES_BEGIN}\n{STOP_RULES_END}\n");
        assert_eq!(stop_rules_block(&text), None);
    }
}
