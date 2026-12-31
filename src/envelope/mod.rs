//! Limits on the launcher's push step ([`crate::launcher`]).
//!
//! [`policy`] refuses branches outside the namespace, [`ledger`] caps pull requests and [`scan`]
//! looks for credentials.
//!
//! An alias's files live in the data-local directory, outside the driven repository, so a
//! `git add -A` there cannot commit them. Without such a directory callers refuse; there is no
//! `/tmp` fallback, which could land inside a repository.
//!
//! This is a client-side control, not a guarantee. The real boundaries are the sandbox, the
//! remote's branch protection and the credential's scope.
//!
//! ## Residual exposure: an agent can write the status that unparks it
//!
//! Disclosed, not closed: nothing stops the driven agent from writing `status: passed` into the
//! `*-VERIFICATION.md` that [`crate::driver::router`] decides from. That is not a push, so nothing
//! here sees it. GSD's `stale` status is a partial mitigation: the router honors it only when it
//! is literally on disk, and an agent can write summary and verification together.

pub mod ledger;
pub mod policy;
pub mod scan;

use std::path::{Path, PathBuf};

const APP_SUBDIR: &str = "gsd-meta-manager";

const ENVELOPE_SUBDIR: &str = "envelope";

/// Overrides the envelope root, so tests never touch the real `~/.local/share`. It only moves where
/// the ledger is; policy is compiled in, so no value turns a refusal into an allow.
pub const ENVELOPE_ROOT_ENV: &str = "GSD_MM_ENVELOPE_ROOT";

/// `None` rather than a fallback: no second-choice directory is guaranteed to be outside a
/// repository.
pub fn envelope_root() -> Option<PathBuf> {
    if let Some(override_root) = std::env::var_os(ENVELOPE_ROOT_ENV) {
        if !override_root.is_empty() {
            return Some(PathBuf::from(override_root));
        }
    }
    dirs::data_local_dir().map(|d| d.join(APP_SUBDIR).join(ENVELOPE_SUBDIR))
}

/// `None` for an alias that is not a plain path component.
pub fn envelope_dir(alias: &str) -> Option<PathBuf> {
    let root = envelope_root()?;
    envelope_dir_in(&root, alias)
}

/// Validates before the `join`: a traversal check must not depend on the filesystem. `&str` +
/// `Option` on purpose, so every caller must decide about an unusable alias.
pub fn envelope_dir_in(root: &Path, alias: &str) -> Option<PathBuf> {
    if !crate::journal::is_plain_path_component(alias) {
        return None;
    }
    Some(root.join(alias))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This module's source, so a test can pin the disclosure in the module doc.
    const OWN_SOURCE: &str = include_str!("mod.rs");

    #[test]
    fn the_residual_exposure_is_disclosed_as_open_and_its_mitigation_named_partial() {
        let doc = OWN_SOURCE.split("\npub mod ").next().unwrap();
        for said in [
            "//! ## Residual exposure",
            "//! Disclosed, not closed",
            "partial mitigation: ",
        ] {
            assert!(doc.contains(said), "the module doc must say {said:?}");
        }
    }

    #[test]
    fn a_hostile_alias_yields_no_envelope_directory_at_all() {
        for hostile in [
            "",
            ".",
            "..",
            "../escaped",
            "a/b",
            "/etc/passwd",
            "./x",
            "x/",
        ] {
            assert!(
                envelope_dir_in(Path::new("/data/envelope"), hostile).is_none(),
                "{hostile:?} must not be joined into an envelope path"
            );
        }

        // Look-alikes stay inside the root and render identically, so one visible envelope would be
        // two, credential scope included.
        for (visible, look_alike) in crate::test_support::LOOK_ALIKE_PAIRS {
            assert!(
                envelope_dir_in(Path::new("/data/envelope"), look_alike).is_none(),
                "{look_alike:?} renders exactly as {visible:?} and must not be \
                 joined into an envelope path beside it"
            );
            assert!(
                envelope_dir_in(Path::new("/data/envelope"), visible).is_some(),
                "{visible:?} must still name its envelope root — the refusal \
                 above must be about the invisible bytes, not about the pair"
            );
        }
    }

    #[test]
    fn a_plain_alias_hangs_directly_off_the_supplied_root() {
        assert_eq!(
            envelope_dir_in(Path::new("/data/envelope"), "alpha"),
            Some(PathBuf::from("/data/envelope/alpha"))
        );
    }
}
