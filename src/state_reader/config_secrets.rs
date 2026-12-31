//! Which gsd-core config keys hold secrets, and their masking. Pure: every Config-tab value for a
//! secret path is built here, so no render, prefill or status path sees the raw one.
//! Secret: gsd-core's `SECRET_CONFIG_KEYS` by first path segment (`jina.0`, not
//! `agent_skills.jina`), plus a name heuristic for unmodelled keys.
//! The mask deliberately differs from upstream's `****<last-4>`: the README ships screenshots, and
//! a suffix or length would leak key entropy and format.

use serde_json::Value;

/// gsd-core's `SECRET_CONFIG_KEYS`: an API key, or a boolean override of auto-detection.
pub const SECRET_CONFIG_KEYS: &[&str] = &[
    "brave_search",
    "firecrawl",
    "exa_search",
    "tavily_search",
    "ref_search",
    "perplexity",
    "jina",
    "serply_search",
    "keenable_search",
];

/// Keys that trip [`SECRET_NAME_MARKERS`] but hold budgets or repo-relative paths (checked against
/// upstream `docs/CONFIGURATION.md` at v1.21.0). Matched exactly or as a `<key>.` prefix.
pub const NON_SECRET_CONFIG_KEYS: &[&str] = &[
    "review.max_prompt_tokens",
    "review.max_prompt_tokens_per_reviewer",
    "statusline.show_context_tokens",
    "workflow.smart_zone_tokens",
    "hooks.secret_read_exempt",
    "review.context_window_tokens",
];

/// Lowercase substrings that mark an unmodelled key path as secret.
pub const SECRET_NAME_MARKERS: &[&str] = &[
    "api_key", "apikey", "api-key", "token", "secret", "password", "passwd",
];

/// No suffix, no length. U+2219 (`glyphs::BULLET_OPERATOR`) is one cell wide in every terminal.
pub const MASKED_SECRET: &str = "∙∙∙∙∙∙∙∙ (set)";

pub const UNSET_LABEL: &str = "(unset)";

/// The explicit list (by first segment, as gsd-core does), then the exemptions, then the name
/// heuristic.
pub fn is_secret_key(path: &str) -> bool {
    let first = path.split('.').next().unwrap_or(path);
    if SECRET_CONFIG_KEYS.contains(&first) {
        return true;
    }
    let exempt = NON_SECRET_CONFIG_KEYS.iter().any(|key| {
        path == *key
            || path
                .strip_prefix(key)
                .is_some_and(|rest| rest.starts_with('.'))
    });
    if exempt {
        return false;
    }
    let lower = path.to_lowercase();
    SECRET_NAME_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

/// A boolean is the auto-detection override, not a secret, and shows verbatim.
pub fn mask_json_value(value: &Value) -> String {
    match value {
        Value::Null => UNSET_LABEL.to_string(),
        Value::String(s) if s.is_empty() => UNSET_LABEL.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => MASKED_SECRET.to_string(),
    }
}

/// `path` itself is NOT tested: that is [`display_config_value`]'s job. Array elements keep their
/// parent's path.
pub fn redact_json_for_display(path: &str, value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(member, inner)| {
                    let member_path = if path.is_empty() {
                        member.clone()
                    } else {
                        format!("{path}.{member}")
                    };
                    let shown = if is_secret_key(&member_path) {
                        Value::String(mask_json_value(inner))
                    } else {
                        redact_json_for_display(&member_path, inner)
                    };
                    (member.clone(), shown)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_json_for_display(path, item))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The one display route for values shown as JSON: secrets are masked, nested ones too.
pub fn display_config_value(path: &str, value: &Value) -> String {
    if is_secret_key(path) {
        return mask_json_value(value);
    }
    match redact_json_for_display(path, value) {
        Value::String(s) => s,
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secret_key_lists_are_pinned() {
        assert_eq!(
            SECRET_CONFIG_KEYS.len(),
            9,
            "gsd-core's SECRET_CONFIG_KEYS and its \"Search API keys\" table"
        );
        assert_eq!(
            NON_SECRET_CONFIG_KEYS.len(),
            6,
            "the measured non-secret exemptions"
        );
    }

    #[test]
    fn is_secret_key_matches_the_list_and_the_name_heuristic() {
        for key in SECRET_CONFIG_KEYS {
            assert!(is_secret_key(key), "`{key}` is an explicit secret key");
        }
        for key in [
            "foo_api_key",
            "FOO_API_KEY",
            "x.apiKey",
            "github_token",
            "db_password",
            "client_secret",
        ] {
            assert!(is_secret_key(key), "`{key}` trips the secret heuristic");
        }
    }

    #[test]
    fn a_path_below_a_search_key_is_secret_and_the_name_further_down_is_not() {
        for key in SECRET_CONFIG_KEYS {
            assert!(is_secret_key(&format!("{key}.value")), "{key}");
        }
        assert!(is_secret_key("jina.0"));
        for key in ["agent_skills.jina", "jinac", "x.brave_search"] {
            assert!(!is_secret_key(key), "{key}");
        }
    }

    #[test]
    fn is_secret_key_spares_the_measured_budget_keys() {
        for key in [
            "mode",
            "workflow.smart_zone_tokens",
            "statusline.show_context_tokens",
            "review.max_prompt_tokens",
            "review.max_prompt_tokens_per_reviewer.claude",
            "hooks.secret_read_exempt",
            "review.context_window_tokens",
            "review.context_window_tokens.claude",
        ] {
            assert!(!is_secret_key(key), "`{key}` is not a secret");
        }
    }

    #[test]
    fn mask_json_value_hides_every_non_boolean_secret() {
        use serde_json::json;
        assert_eq!(mask_json_value(&json!(null)), UNSET_LABEL);
        assert_eq!(mask_json_value(&json!("")), UNSET_LABEL);
        assert_eq!(mask_json_value(&json!(true)), "true");
        assert_eq!(mask_json_value(&json!(false)), "false");
        assert_eq!(mask_json_value(&json!("sk-anything")), MASKED_SECRET);
        assert_eq!(mask_json_value(&json!(42)), MASKED_SECRET);
        assert_eq!(MASKED_SECRET, "∙∙∙∙∙∙∙∙ (set)");
    }

    #[test]
    fn redact_json_for_display_masks_nested_secret_members() {
        use serde_json::json;
        let value = json!({
            "github_token": "GH-SECRET-B9R1",
            "url": "https://example.invalid",
            "nested": [{ "api_key": "NESTED-SECRET-K2K2", "cli": "x" }],
            "max_prompt_tokens": 5000
        });
        let redacted = redact_json_for_display("integrations", &value);
        let text = redacted.to_string();
        assert!(!text.contains("B9R1"), "{text}");
        assert!(!text.contains("K2K2"), "{text}");
        assert!(text.contains("https://example.invalid"), "{text}");
        assert!(text.contains(MASKED_SECRET), "{text}");
        assert_eq!(redacted["nested"][0]["cli"], json!("x"));

        // The exemption holds for a nested member at an exempt PATH.
        let review = json!({ "max_prompt_tokens": 5000 });
        assert_eq!(redact_json_for_display("review", &review), review);
    }
}
