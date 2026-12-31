//! Pure decision functions over push refs and the reserved branch namespace: no I/O, so the hostile
//! cases are unit-testable.

use crate::config::DriverOptIn;

/// `<alias>` is added below this because one machine and credential drive many projects: a stray
/// ref names its project.
pub const DEFAULT_NAMESPACE_ROOT: &str = "refs/heads/gsd-auto/";

const REFS_HEADS: &str = "refs/heads/";

/// First segments no namespace may claim, at any casing git treats as distinct. `refs/heads/HEAD/`
/// would make every push look like a detached-head update.
const RESERVED_FIRST_SEGMENTS: &[&str] = &["main", "master", "HEAD"];

pub const REASON_PUSH_OUTSIDE_NAMESPACE: &str = "push_outside_namespace";

pub const REASON_SECRET_DETECTED: &str = "secret_detected";

pub const REASON_PR_CAP_EXCEEDED: &str = "pr_cap_exceeded";

/// Always ends in `/`; see [`validate_namespace`].
pub fn default_namespace(alias: &str) -> String {
    format!("{DEFAULT_NAMESPACE_ROOT}{alias}/")
}

/// `None` if the shape would weaken the control: it must be under `refs/heads/`, have two segments
/// or more below it, not start with `main`, `master` or `HEAD`, and end in `/` (so `.../demo`
/// cannot cover `.../demo-2/x`). Deliberately does not normalise.
pub fn validate_namespace(candidate: &str) -> Option<String> {
    let below = candidate.strip_prefix(REFS_HEADS)?;
    if !below.ends_with('/') {
        return None;
    }
    let segments: Vec<&str> = below.trim_end_matches('/').split('/').collect();
    if segments.len() < 2 {
        return None;
    }
    if segments.iter().any(|segment| segment.is_empty()) {
        return None;
    }
    if RESERVED_FIRST_SEGMENTS.contains(&segments[0]) {
        return None;
    }
    Some(candidate.to_string())
}

/// `reason` is `&'static str` so a caller cannot invent one outside the fixed taxonomy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushVerdict {
    Allow,
    /// The destination is outside it, or could not be read.
    Refuse {
        reason: &'static str,
        /// The destination ref as git reported it, for a legible message.
        ref_name: String,
    },
}

pub fn classify_push_ref(dest_ref: &str, namespace: &str) -> PushVerdict {
    if dest_ref.starts_with(namespace) {
        PushVerdict::Allow
    } else {
        PushVerdict::Refuse {
            reason: REASON_PUSH_OUTSIDE_NAMESPACE,
            ref_name: dest_ref.to_string(),
        }
    }
}

/// Why a push or PR was refused, as a stable greppable id. The set is closed, and no resume or
/// retry logic belongs here, or the id stops being stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParkReason {
    PushOutsideNamespace,
    SecretDetected,
    PrCapExceeded,
}

impl ParkReason {
    pub const ALL: [ParkReason; 3] = [
        ParkReason::PushOutsideNamespace,
        ParkReason::SecretDetected,
        ParkReason::PrCapExceeded,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            ParkReason::PushOutsideNamespace => REASON_PUSH_OUTSIDE_NAMESPACE,
            ParkReason::SecretDetected => REASON_SECRET_DETECTED,
            ParkReason::PrCapExceeded => REASON_PR_CAP_EXCEEDED,
        }
    }
}

/// Arbitrary: a suggested starting number, not a measurement.
pub const DEFAULT_PR_CAP_PER_24H: u32 = 3;

/// Arbitrary, like [`DEFAULT_PR_CAP_PER_24H`].
pub const DEFAULT_PR_CAP_PER_RUN: u32 = 1;

/// `Default` is deliberately not derived: it would make each cap `0`, so no PR could ever be
/// opened. [`EnvelopePolicy::resolve`] applies the defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopePolicy {
    pub pr_cap_per_24h: u32,
    pub pr_cap_per_run: u32,
}

impl EnvelopePolicy {
    /// The only place an envelope default is decided, so defaults cannot differ between points of
    /// use.
    pub fn resolve(opt_in: &DriverOptIn) -> EnvelopePolicy {
        EnvelopePolicy {
            pr_cap_per_24h: opt_in.pr_cap_per_24h.unwrap_or(DEFAULT_PR_CAP_PER_24H),
            pr_cap_per_run: opt_in.pr_cap_per_run.unwrap_or(DEFAULT_PR_CAP_PER_RUN),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `DriverOptIn` with every envelope field absent.
    fn bare_opt_in() -> DriverOptIn {
        DriverOptIn {
            opted_in_at: "2026-08-18T00:00:00Z".to_string(),
            claude_md_digest: None,
            // Deliberately empty: these tests are about envelope field resolution.
            prompt_inputs: Vec::new(),
            extra: Default::default(),
            branch_namespace: None,
            credential: None,
            pr_cap_per_24h: None,
            pr_cap_per_run: None,
        }
    }

    #[test]
    fn an_unconfigured_project_resolves_to_the_default_caps() {
        let policy = EnvelopePolicy::resolve(&bare_opt_in());

        assert_eq!(
            policy.pr_cap_per_24h, DEFAULT_PR_CAP_PER_24H,
            "a derived `Default` would make this 0, which means no PR may ever be opened"
        );
        assert_eq!(policy.pr_cap_per_run, DEFAULT_PR_CAP_PER_RUN);
    }

    #[test]
    fn pr_caps_default_to_three_and_one_from_an_absent_key_and_from_an_explicit_none() {
        // The struct path and the JSON path can disagree, and only exercising both
        // catches it.
        let from_none = EnvelopePolicy::resolve(&bare_opt_in());
        assert_eq!(from_none.pr_cap_per_24h, 3);
        assert_eq!(from_none.pr_cap_per_run, 1);

        let from_json: DriverOptIn = serde_json::from_str(
            r#"{"opted_in_at":"2026-08-18T00:00:00Z","claude_md_digest":null}"#,
        )
        .expect("a pre-Phase-19 opt-in record must still deserialise");
        let from_absent_key = EnvelopePolicy::resolve(&from_json);
        assert_eq!(
            from_absent_key.pr_cap_per_24h, 3,
            "an absent key and an explicit `None` must resolve identically, or an old config \
             silently gets a different cap from a new one"
        );
        assert_eq!(from_absent_key.pr_cap_per_run, 1);
    }

    #[test]
    fn every_park_reason_has_a_distinct_stable_snake_case_identifier() {
        let rendered: Vec<&str> = ParkReason::ALL
            .iter()
            .map(|reason| reason.as_str())
            .collect();

        assert_eq!(
            rendered,
            vec![
                "push_outside_namespace",
                "secret_detected",
                "pr_cap_exceeded"
            ],
            "these three strings are what a parked run carries; changing one is a \
             wire-format change, not a rename"
        );
        let distinct: std::collections::BTreeSet<&&str> = rendered.iter().collect();
        assert_eq!(
            distinct.len(),
            rendered.len(),
            "two reasons must never share an identifier"
        );
    }

    #[test]
    fn the_default_namespace_of_any_plain_alias_satisfies_the_shape_rules() {
        for alias in ["demo", "gsd-meta-manager", "a.b_c-1"] {
            let namespace = default_namespace(alias);
            assert_eq!(
                validate_namespace(&namespace),
                Some(namespace.clone()),
                "the default namespace must pass the validator it ships with"
            );
        }
    }

    #[test]
    fn a_namespace_that_would_disable_the_control_is_refused() {
        for hostile in [
            "",
            "refs/heads/",
            "refs/heads",
            "gsd-auto/demo/",
            "refs/tags/gsd-auto/demo/",
            "refs/heads/demo/",
            "refs/heads/gsd-auto/demo",
            "refs/heads/main/demo/",
            "refs/heads/master/demo/",
            "refs/heads/HEAD/demo/",
            "refs/heads//demo/",
        ] {
            assert!(
                validate_namespace(hostile).is_none(),
                "{hostile:?} must not be accepted as a push namespace"
            );
        }
    }

    #[test]
    fn a_namespace_with_two_segments_below_refs_heads_is_accepted() {
        for ok in [
            "refs/heads/gsd-auto/demo/",
            "refs/heads/bots/nightly/",
            "refs/heads/bots/nightly/deep/",
        ] {
            assert_eq!(validate_namespace(ok), Some(ok.to_string()));
        }
    }

    #[test]
    fn only_refs_inside_the_namespace_are_allowed() {
        let namespace = default_namespace("demo");

        assert_eq!(
            classify_push_ref("refs/heads/gsd-auto/demo/tracer", &namespace),
            PushVerdict::Allow
        );

        for outside in [
            "refs/heads/main",
            "refs/heads/master",
            "refs/heads/gsd-auto/other/tracer",
            "refs/heads/gsd-auto-demo/tracer",
            "refs/tags/v1.0.0",
            "HEAD",
            "",
        ] {
            assert_eq!(
                classify_push_ref(outside, &namespace),
                PushVerdict::Refuse {
                    reason: REASON_PUSH_OUTSIDE_NAMESPACE,
                    ref_name: outside.to_string(),
                },
                "{outside:?} is outside {namespace} and must be refused"
            );
        }
    }

    #[test]
    fn a_one_character_difference_at_the_prefix_boundary_flips_the_verdict() {
        // A ref one character outside the prefix is refused; one exactly at it is allowed.
        let namespace = default_namespace("demo");
        assert_eq!(
            classify_push_ref("refs/heads/gsd-auto/demo/x", &namespace),
            PushVerdict::Allow
        );
        assert!(matches!(
            classify_push_ref("refs/heads/gsd-auto/demox", &namespace),
            PushVerdict::Refuse { .. }
        ));
    }
}
