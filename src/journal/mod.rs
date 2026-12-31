//! Helpers for path components, watcher changes, digests, redaction and log tailing.
//! Parsing is tolerant: nothing under `src/` opts into `deny_unknown_fields`, enforced by
//! `tests/spawn_seam_guard.rs`.

pub mod reader;
pub mod redact;

use std::path::{Component, Path};

/// Bytes one tail read consumes at most; a line that cannot complete within it would stall the
/// cursor forever. 4 MiB is untuned.
pub const MAX_TAIL_BYTES: u64 = 4 * 1024 * 1024;

/// Whether `value` is exactly one plain path component usable as an identity (alias, run id,
/// phase). Only `[A-Za-z0-9._-]` passes, so blank, control and look-alike characters cannot.
/// Comparing back to the input refuses `./x` and `x/`, which `components()` normalises away. No
/// filesystem access: it would follow symlinks an agent can plant.
pub fn is_plain_path_component(value: &str) -> bool {
    // Redundant with the alphabet clause below, but kept: `crate::registry::Alias::new` asks the
    // same questions for its messages. Blankness uses the one shared predicate, not `trim`.
    if !crate::text::carries_visible_content(value) {
        return false;
    }
    // A separate question from visibility: `"a\nEVIL"` is visible and still no name.
    if value.chars().any(|c| c.is_control()) {
        return false;
    }
    // `"demo\u{200b}"` renders as `"demo"` but names a different directory.
    if crate::text::carries_invisible_formatting(value) {
        return false;
    }
    // The allow-list: unlike the deny-lists above, it cannot be one code point short.
    if !value.chars().all(crate::text::is_identity_char) {
        return false;
    }
    let mut components = Path::new(value).components();
    let Some(Component::Normal(name)) = components.next() else {
        return false;
    };
    if components.next().is_some() {
        return false;
    }
    name == std::ffi::OsStr::new(value)
}

/// `sha256:` plus 64 hex digits, for the opt-in's prompt files: a `git pull` can change them, so
/// this must resist crafted collisions. The prefix keeps a recorded `fnv1a64:` value from comparing
/// equal.
/// Hex by hand: `sha2` 0.11's output has no `LowerHex`.
pub fn sha256_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    hasher.update(bytes);

    let mut out = String::from("sha256:");
    for byte in hasher.finalize() {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// `Hash` is load-bearing: the watcher's debounce dedups per `(root, classification)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// A launcher run's directory, `DIRECTION.md` or `LOG.md`: refreshes that run and never
    /// re-parses the project, since the launcher writes these often.
    DriverRun {
        /// The run directory's name, which is the run id.
        run_id: String,
    },
    /// Paths under `drivers/` that nothing reads (a re-parse per heartbeat would be a denial of
    /// service), and everything under `.planning/meta-manager/runs/`, which is inert.
    Ignored,
    /// Everything else: the project is re-parsed.
    Planning,
}

/// Pure, no filesystem access: it runs on the `notify` debouncer thread. `Planning` is the default,
/// so an unknown shape never silently loses a re-parse.
/// Ignoring anchors on the full `.planning/meta-manager/` prefix, never a bare `runs`; `drivers/`
/// is an allowlist.
pub fn classify_change(project_root: &Path, changed_path: &Path) -> ChangeKind {
    let Ok(relative) = changed_path.strip_prefix(project_root) else {
        // Not under this project at all.
        return ChangeKind::Planning;
    };

    let mut parts: Vec<&str> = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => match name.to_str() {
                Some(name) => parts.push(name),
                // Non-UTF-8 component: unrecognised, so it takes the default.
                None => return ChangeKind::Planning,
            },
            // `..`, a root or a prefix: not a plain descendant. Normalising would be the filesystem
            // access this function forbids.
            _ => return ChangeKind::Planning,
        }
    }

    if parts.len() >= 3
        && parts[0] == ".planning"
        && parts[1] == "meta-manager"
        && parts[2] == "runs"
    {
        return ChangeKind::Ignored;
    }

    if parts.len() >= 3
        && parts[0] == ".planning"
        && parts[1] == "meta-manager"
        && parts[2] == "drivers"
    {
        return match parts.as_slice() {
            [_, _, _, run_id] | [_, _, _, run_id, "DIRECTION.md" | "LOG.md"] => {
                ChangeKind::DriverRun {
                    run_id: (*run_id).to_string(),
                }
            }
            // The bare `drivers` directory, a splice temp, `state.json`, a lock,
            // an editor swap file, a deeper path: nothing reads them.
            _ => ChangeKind::Ignored,
        };
    }

    ChangeKind::Planning
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_change_ignores_every_legacy_runs_path() {
        let root = Path::new("/home/user/projects/myapp");
        let run = ".planning/meta-manager/runs/2026-07-28T14-03-11Z-a3f9";
        let cases = [
            ".planning/meta-manager/runs".to_string(),
            ".planning/meta-manager/runs/.gitignore".to_string(),
            ".planning/meta-manager/runs/active".to_string(),
            ".planning/meta-manager/runs/run.lock".to_string(),
            run.to_string(),
            format!("{run}/journal.jsonl"),
            format!("{run}/run.json"),
            format!("{run}/inbox/x"),
            format!("{run}/inbox.jsonl"),
            format!("{run}/nested/run.json"),
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, &root.join(&case)),
                ChangeKind::Ignored,
                "{case} is a legacy run path and must be ignored"
            );
        }
    }

    #[test]
    fn classify_change_names_state_md_as_planning() {
        let root = Path::new("/home/user/projects/myapp");
        let cases = [
            ".planning/STATE.md",
            ".planning/ROADMAP.md",
            ".planning/phases/16-run-journal-state-substrate/16-01-PLAN.md",
            ".planning/meta-manager/QUEUE.md",
            "src/main.rs",
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, &root.join(case)),
                ChangeKind::Planning,
                "{case} must classify as a planning write"
            );
        }
    }

    #[test]
    fn classify_change_does_not_treat_a_bare_runs_directory_as_inert() {
        let root = Path::new("/home/user/projects/myapp");
        let cases = [
            // A project's own `runs/` under `.planning/`: the inert prefix is `meta-manager/runs/`.
            ".planning/runs/2026-07-28T14-03-11Z-a3f9/journal.jsonl",
            ".planning/runs/anything",
            ".planning/runs/x",
            "meta-manager/runs/2026-07-28T14-03-11Z-a3f9/journal.jsonl",
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, &root.join(case)),
                ChangeKind::Planning,
                "{case} must keep re-parsing the project"
            );
        }
    }

    #[test]
    fn classify_change_routes_driver_run_paths() {
        let root = Path::new("/home/user/projects/myapp");
        let run_id = "20261020-driver-tab";
        let cases = [
            // The run directory appearing or disappearing.
            ".planning/meta-manager/drivers/20261020-driver-tab",
            ".planning/meta-manager/drivers/20261020-driver-tab/DIRECTION.md",
            ".planning/meta-manager/drivers/20261020-driver-tab/LOG.md",
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, &root.join(case)),
                ChangeKind::DriverRun {
                    run_id: run_id.to_string()
                },
                "{case} must classify as a driver run change"
            );
        }
    }

    #[test]
    fn classify_change_ignores_every_other_drivers_path() {
        let root = Path::new("/home/user/projects/myapp");
        let run = ".planning/meta-manager/drivers/20261020-driver-tab";
        let cases = [
            format!("{run}/state.json"),
            format!("{run}/.DIRECTION.md.fm.abc"),
            format!("{run}/.DIRECTION.md.edit"),
            format!("{run}/launcher.lock"),
            format!("{run}/DIRECTION.lock"),
            format!("{run}/.DIRECTION.md.edit.swp"),
            format!("{run}/a/b/c"),
            // Deeper paths named like the allowed files are still deeper paths.
            format!("{run}/a/DIRECTION.md"),
            format!("{run}/LOG.md/x"),
            // The bare drivers directory itself names no run.
            ".planning/meta-manager/drivers".to_string(),
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, &root.join(&case)),
                ChangeKind::Ignored,
                "{case} must be ignored"
            );
        }
    }

    #[test]
    fn classify_change_keeps_a_project_owned_drivers_dir_as_planning() {
        let root = Path::new("/home/user/projects/myapp");
        // No `meta-manager` component: the project's own directory, whose writes
        // must keep re-parsing the project.
        for case in [
            ".planning/drivers/x/DIRECTION.md",
            ".planning/drivers/x",
            ".planning/runs/x",
            "drivers/x/DIRECTION.md",
            ".planning/meta-manager/QUEUE.md",
        ] {
            assert_eq!(
                classify_change(root, &root.join(case)),
                ChangeKind::Planning,
                "{case} is not the launcher's drivers directory"
            );
        }
    }

    #[test]
    fn classify_change_returns_planning_for_a_path_outside_the_project() {
        let root = Path::new("/home/user/projects/myapp");
        let cases = [
            "/home/user/projects/other/.planning/meta-manager/runs/RID/journal.jsonl",
            "/etc/passwd",
            "/home/user/projects/myapp-sibling/.planning/STATE.md",
        ];
        for case in cases {
            assert_eq!(
                classify_change(root, Path::new(case)),
                ChangeKind::Planning,
                "{case} is outside the project and must classify as planning"
            );
        }
    }

    #[test]
    fn sha256_digest_is_prefixed_and_is_sixty_four_lowercase_hex_digits() {
        // A known vector, so this fails if the function stops being SHA-256.
        let digest = sha256_digest(b"abc");
        assert_eq!(
            digest, "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "the published SHA-256 vector for `abc`; comparing the function with \
             itself would not detect a swap to a different hash"
        );

        let hex = digest
            .strip_prefix("sha256:")
            .expect("the prefix is what keeps a legacy value from comparing equal");
        assert_eq!(hex.len(), 64, "SHA-256 renders as 64 hex digits");
        assert!(
            hex.chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
            "lowercase hex only, so two records of the same bytes compare as \
             strings without normalising. Got: {hex}"
        );
    }

    #[test]
    fn two_different_inputs_produce_different_sha256_digests() {
        assert_ne!(sha256_digest(b"one"), sha256_digest(b"two"));
        // A single flipped byte must move the digest.
        assert_ne!(
            sha256_digest(b"CLAUDE.md v1"),
            sha256_digest(b"CLAUDE.md v2")
        );
    }

    #[test]
    fn only_a_single_plain_component_is_accepted_as_a_run_id() {
        assert!(is_plain_path_component("2026-07-28T14-03-11Z-a3f9"));
        assert!(is_plain_path_component("RID"));

        // Acceptances first: a tightening that refused a legitimate value would be the worse
        // defect.
        for legitimate in ["20", "2.1", "2026-08-19T12-00-00Z-aaaa", "demo", "99"] {
            assert!(
                is_plain_path_component(legitimate),
                "{legitimate:?} is a shape the tree passes through this seam and \
                 must keep passing"
            );
        }

        // Blank shapes come from the shared `test_support::DEGENERATE`, so a new shape lands here
        // without copying.
        let structural_hostiles = [
            ".",
            "..",
            "../escaped",
            "../../../../escaped",
            "a/b",
            "/etc/passwd",
            "/",
            "./escaped",
            "escaped/",
            "a/../b",
            // An embedded control character: refused by the control clause, not the blankness one.
            "a\nEVIL",
        ];
        for hostile in crate::test_support::DEGENERATE
            .iter()
            .chain(structural_hostiles.iter())
            .copied()
        {
            assert!(
                !is_plain_path_component(hostile),
                "{hostile:?} must not be accepted as a run id"
            );
        }
    }

    /// `"demo\u{200b}"` renders as `"demo"`: accepting both gives two envelope and credential paths
    /// no reader can tell apart.
    #[test]
    fn a_look_alike_identity_never_resolves_beside_its_visible_twin() {
        let envelope_root = Path::new("/data/envelope");

        for (visible, look_alike) in crate::test_support::LOOK_ALIKE_PAIRS {
            assert!(
                is_plain_path_component(visible),
                "{visible:?} is the visible member of a look-alike pair and must \
                 keep being accepted — a refusal that swallowed both members \
                 would close the harm by making the tool unusable"
            );
            assert!(
                !is_plain_path_component(look_alike),
                "{look_alike:?} renders exactly as {visible:?} and carries \
                 different bytes; accepting both is how two identities that no \
                 reader can distinguish both resolve"
            );
            assert!(
                crate::envelope::envelope_dir_in(envelope_root, look_alike).is_none(),
                "{look_alike:?} must not name an envelope root beside \
                 {visible:?}'s — pass 6 reproduced exactly two roots rendering \
                 as one"
            );
            assert!(
                crate::envelope::envelope_dir_in(envelope_root, visible).is_some(),
                "{visible:?} must still name its envelope root"
            );
        }
    }

    /// Invisible characters outside a short list of ranges (bidi override, tag character, soft
    /// hyphen); the finite alphabet refuses them all.
    #[test]
    fn an_identity_outside_the_alphabet_names_nothing_at_any_seam() {
        let envelope_root = Path::new("/data/envelope");

        for outside in [
            "demo\u{202e}",
            "2\u{202e}0",
            "2\u{e0041}0",
            "2\u{ad}0",
            "\u{434}\u{435}\u{43c}\u{43e}", // Cyrillic — no invisible byte at all
            "d\u{e9}mo",                    // visible accented Latin
        ] {
            assert!(
                !is_plain_path_component(outside),
                "{outside:?} is outside the identity alphabet and must not name \
                 a run directory, envelope root, credential scope or phase token"
            );
            assert!(
                crate::envelope::envelope_dir_in(envelope_root, outside).is_none(),
                "{outside:?} must not name an envelope root"
            );
        }

        // Every legitimate identity the suite pins is drawn from the alphabet.
        for accepted in [
            "20",
            "2.1",
            "2026-08-19T12-00-00Z-aaaa",
            "demo",
            "99",
            "RID",
        ] {
            assert!(
                is_plain_path_component(accepted),
                "{accepted:?} is a pinned legitimate identity and must keep \
                 being accepted — a narrowing that swallowed these would close \
                 the harm by making the tool unusable"
            );
        }
    }
}
