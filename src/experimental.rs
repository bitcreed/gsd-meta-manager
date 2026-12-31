//! The experimental startup flag: every driver surface hangs off it, because the driver runs an
//! agent on a real repository.
//! Parse and env read are separate because `std::env::set_var` is unsound under the parallel test
//! harness.

pub const EXPERIMENTAL_FEATURES_ENV: &str = "GSDMM_EXPERIMENTAL_FEATURES";

/// `1`, `true`, `yes`, `on` (any case, trimmed) are on; all else is off. Not a presence test: `=0`
/// or a typo must not enable an agent on the user's repository.
pub fn experimental_features_enabled_from(raw: Option<&str>) -> bool {
    let Some(value) = raw else {
        return false;
    };
    let value = value.trim();
    ["1", "true", "yes", "on"]
        .iter()
        .any(|truthy| value.eq_ignore_ascii_case(truthy))
}

/// The only production read of this variable, called once, so two surfaces cannot disagree
/// mid-session.
pub fn experimental_features_enabled() -> bool {
    experimental_features_enabled_from(std::env::var(EXPERIMENTAL_FEATURES_ENV).ok().as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_documented_truthy_spellings_turn_the_flag_on() {
        for raw in ["1", "true", "yes", "on"] {
            assert!(
                experimental_features_enabled_from(Some(raw)),
                "{raw:?} is one of the four documented truthy values"
            );
        }
    }

    #[test]
    fn the_truthy_set_is_case_insensitive_and_whitespace_trimmed() {
        for raw in ["TRUE", "True", "On", "YES", "  yes  ", "\ttrue\n", " 1 "] {
            assert!(
                experimental_features_enabled_from(Some(raw)),
                "{raw:?} must parse truthy: the set is ASCII-case-insensitive \
                 and surrounding whitespace is trimmed"
            );
        }
    }

    /// Unset is off.
    #[test]
    fn an_unset_variable_leaves_the_experimental_surfaces_off() {
        assert!(!experimental_features_enabled_from(None));
    }

    #[test]
    fn the_explicit_falsey_spellings_turn_the_flag_off() {
        for raw in ["0", "false", "FALSE", "no", "off", "Off", " 0 "] {
            assert!(
                !experimental_features_enabled_from(Some(raw)),
                "{raw:?} must parse falsey — this is why the flag is not a \
                 presence test"
            );
        }
    }

    /// `FOO=` gives the empty string, which is off.
    #[test]
    fn an_empty_or_whitespace_only_value_is_off() {
        assert!(!experimental_features_enabled_from(Some("")));
        assert!(!experimental_features_enabled_from(Some("   ")));
    }

    /// A typo must not enable anything, so the truthy set is closed.
    #[test]
    fn an_unrecognised_value_is_off_rather_than_on() {
        for raw in ["maybe", "ture", "1 1", "yes please", "enabled", "2"] {
            assert!(
                !experimental_features_enabled_from(Some(raw)),
                "{raw:?} is not in the closed truthy set and must be off"
            );
        }
    }

    /// The name lives in one literal, shared by docs, tests and reader.
    #[test]
    fn the_env_var_is_named_once_and_carries_the_gsdmm_prefix() {
        assert_eq!(EXPERIMENTAL_FEATURES_ENV, "GSDMM_EXPERIMENTAL_FEATURES");
    }
}
