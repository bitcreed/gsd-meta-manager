//! Per-session handoff files: the filename grammar, the bounded listing and
//! the bounded body read (quick task 261201-89h, I-89h-1, I-89h-2, I-89h-4,
//! I-89h-8).
//!
//! Since gsd-core v1.24.0 (#6796 / #6797 / #6798, ADR-4962) `/gsd-pause-work`
//! writes `.planning/HANDOFF.<session_id>.json` or
//! `.planning/HANDOFF.latest.<role_id>.json` (and `/gsd-resume-work --role`
//! renames the latter to `HANDOFF.claimed.<role_id>.<session_id>.json`); the
//! legacy `HANDOFF.json` is written only for a session with no id. This module
//! is this build's follower of upstream's grammar, which has one owner,
//! `classifyHandoffName` in `src/session-store.cts` (v1.24.0, lines 167-190);
//! the statusline (`hooks/gsd-statusline.js`) carries the other follower. The
//! dashboard and the owner inbox (quick task 261201-aox) read them as an
//! observer with no session identity, so ownership (`isOwnHandoff`) is not
//! consulted here and stays the router's question.
//!
//! Upstream facts followed:
//!
//! - Grammar (`session-store.cts:53-57`, `:109-116`, `:167-190`): `latest.<role>`,
//!   `claimed.<role>.<session>` and `<session>`; a role is `ROLE_ID_RE`
//!   (`^[a-z0-9]+(?:-[a-z0-9]+)*$`) of at most 80 characters; a session id is a
//!   fixed point of `sanitizeSessionId` (at most 160 characters, ASCII
//!   `A-Za-z0-9._-`, alphanumeric at both ends, first dot-segment not
//!   `latest` / `claimed` / `json`).
//! - Body (`session-store.cts:236-258`): a regular, non-symlink file of at most
//!   256 KiB (`HANDOFF_MAX_BYTES`) that parses to a JSON object; anything else
//!   is skipped as data, never an error.
//! - Bound (`hooks/gsd-statusline.js:89-90`, `:201-225`): the names are sorted,
//!   the first 64 (`HANDOFF_ENTRY_CAP`) are kept, and only then are the bodies
//!   read, so a refused entry still uses its slot.

use std::path::Path;

/// The most keyed handoff names read per parse (`HANDOFF_ENTRY_CAP`,
/// `hooks/gsd-statusline.js:90`).
pub(crate) const KEYED_HANDOFF_ENTRY_CAP: usize = 64;

/// The largest keyed handoff body read (`HANDOFF_MAX_BYTES`,
/// `session-store.cts:28`).
pub(crate) const KEYED_HANDOFF_MAX_BYTES: u64 = 256 * 1024;

/// `SESSION_ID_MAX` (`session-store.cts:29`).
const SESSION_ID_MAX: usize = 160;

/// `ROLE_ID_MAX` (`session-store.cts:30`).
const ROLE_ID_MAX: usize = 80;

const HANDOFF_PREFIX: &str = "HANDOFF.";
const HANDOFF_SUFFIX: &str = ".json";
const LEGACY_HANDOFF: &str = "HANDOFF.json";

/// Whether `s` is a role id: `^[a-z0-9]+(?:-[a-z0-9]+)*$`, at most 80
/// characters (`ROLE_ID_RE` and `ROLE_ID_MAX`, `session-store.cts:30,54`).
///
/// Also the one role-id rule of the legacy `HANDOFF.json` ownership check.
pub(crate) fn is_role_id(s: &str) -> bool {
    s.len() <= ROLE_ID_MAX
        && s.split('-').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// Whether `s` is a valid session id in a handoff filename: a fixed point of
/// upstream's `sanitizeSessionId` (`session-store.cts:109-116`).
fn is_session_id(s: &str) -> bool {
    let (Some(first), Some(last)) = (s.bytes().next(), s.bytes().next_back()) else {
        return false;
    };
    if s.len() > SESSION_ID_MAX
        || !first.is_ascii_alphanumeric()
        || !last.is_ascii_alphanumeric()
        // `A-Za-z0-9._-` is the identity alphabet: delegate, never respell it.
        || !s.chars().all(crate::text::is_identity_char)
    {
        return false;
    }
    let first_segment = s.split('.').next().unwrap_or("");
    !matches!(first_segment, "latest" | "claimed" | "json")
}

/// The kind of a per-session handoff file name (upstream `classifyHandoffName`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyedHandoff {
    /// `HANDOFF.<session_id>.json`: a role-less session's pause.
    Session,
    /// `HANDOFF.latest.<role_id>.json`: a role slot waiting to be claimed.
    Latest { role_id: String },
    /// `HANDOFF.claimed.<role_id>.<session_id>.json`: a slot a session claimed
    /// and has not consumed.
    Claimed,
}

impl KeyedHandoff {
    /// Why no command resumes this kind, `None` for a role slot (it has one).
    ///
    /// gsd-core v1.24.0 resumes a session file only in the session that wrote it
    /// and never reads another session's claim (resume-project.md:79;
    /// session-store.cts:466-471), so no command started by this app reaches either
    /// (quick task 261201-nhe, I-nhe-1..3).
    pub(crate) fn no_command_reason(&self) -> Option<&'static str> {
        match self {
            Self::Latest { .. } => None,
            Self::Session => Some("only the pausing session resumes it"),
            Self::Claimed => Some("claimed by another session"),
        }
    }
}

/// The kind of `name` when it is a per-session handoff file name: upstream's
/// `latest`, `session` or `claimed` kind. The legacy `HANDOFF.json` is not
/// keyed and gives `None`.
pub(crate) fn classify_keyed_handoff_name(name: &str) -> Option<KeyedHandoff> {
    if name == LEGACY_HANDOFF {
        return None;
    }
    let rest = name.strip_prefix(HANDOFF_PREFIX)?;
    let middle = rest.strip_suffix(HANDOFF_SUFFIX)?;
    if middle.is_empty() {
        return None;
    }
    match middle.split('.').next().unwrap_or("") {
        "latest" => {
            let role_id = middle.strip_prefix("latest.").filter(|r| is_role_id(r))?;
            Some(KeyedHandoff::Latest {
                role_id: role_id.to_owned(),
            })
        }
        "claimed" => {
            let rest = middle.strip_prefix("claimed.")?;
            match rest.find('.') {
                Some(dot)
                    if dot > 0 && is_role_id(&rest[..dot]) && is_session_id(&rest[dot + 1..]) =>
                {
                    Some(KeyedHandoff::Claimed)
                }
                _ => None,
            }
        }
        _ => is_session_id(middle).then_some(KeyedHandoff::Session),
    }
}

/// Whether `name` is a per-session handoff file name.
pub(crate) fn is_keyed_handoff_name(name: &str) -> bool {
    classify_keyed_handoff_name(name).is_some()
}

/// The keyed handoff names in `planning_dir`: grammar-valid only, in byte
/// order, truncated to the first [`KEYED_HANDOFF_ENTRY_CAP`].
///
/// No file-type filter: a non-regular entry still uses its slot, as upstream's
/// refused entry does. A missing or unreadable directory gives no names. A
/// name that is not UTF-8 cannot satisfy the ASCII grammar.
pub(crate) fn keyed_handoff_names(planning_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(planning_dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_keyed_handoff_name(name))
        .collect();
    names.sort();
    names.truncate(KEYED_HANDOFF_ENTRY_CAP);
    names
}

/// The text of a keyed handoff, `None` when it is refused: a symlink, a
/// non-regular file (directory, FIFO), a file over [`KEYED_HANDOFF_MAX_BYTES`],
/// or one that cannot be read.
///
/// The `lstat` runs before an open that follows symlinks; the race between the
/// two is accepted (T-89h-01): the target must still be a regular file within
/// the cap that parses as a JSON object.
pub(crate) fn read_keyed_handoff_text(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > KEYED_HANDOFF_MAX_BYTES {
        return None;
    }
    let text = super::disk_status::read_text_file(path).ok()?;
    // The file can grow after the check.
    (text.len() as u64 <= KEYED_HANDOFF_MAX_BYTES).then_some(text)
}

/// The JSON object of a keyed handoff, `None` for a refused read or a body
/// that is not a JSON object (`{}` is an object and counts, as upstream's).
pub(crate) fn read_keyed_handoff(
    path: &Path,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    let text = read_keyed_handoff_text(path)?;
    match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(serde_json::Value::Object(map)) => Some(map),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(c: char, n: usize) -> String {
        c.to_string().repeat(n)
    }

    #[test]
    fn no_command_reason_follows_the_kind() {
        let latest = KeyedHandoff::Latest {
            role_id: "coordinator".to_owned(),
        };
        assert_eq!(latest.no_command_reason(), None);
        assert_eq!(
            KeyedHandoff::Session.no_command_reason(),
            Some("only the pausing session resumes it")
        );
        assert_eq!(
            KeyedHandoff::Claimed.no_command_reason(),
            Some("claimed by another session")
        );
    }

    #[test]
    fn keyed_names_follow_upstreams_case_table() {
        let keyed = [
            "HANDOFF.latest.coordinator.json".to_string(),
            "HANDOFF.s1.json".to_string(),
            "HANDOFF.a.b.c.json".to_string(),
            "HANDOFF.claimed.coordinator.s1.json".to_string(),
            "HANDOFF.claimed.coordinator.a.b.json".to_string(),
            "HANDOFF.latest.json.json".to_string(),
            "HANDOFF.latest.a-b.json".to_string(),
            "HANDOFF.Latest.json".to_string(),
            "HANDOFF.s_json.json".to_string(),
            "HANDOFF.CLAUDE-uuid_1.json".to_string(),
            format!("HANDOFF.{}.json", run('a', 160)),
            format!("HANDOFF.latest.{}.json", run('a', 80)),
        ];
        for name in &keyed {
            assert!(is_keyed_handoff_name(name), "{name} should be keyed");
        }
        let refused = [
            "HANDOFF.json".to_string(),
            "HANDOFF.latest.json".to_string(),
            "HANDOFF.json.json".to_string(),
            "HANDOFF..json".to_string(),
            "HANDOFF.claimed.coordinator.json".to_string(),
            "handoff.s1.json".to_string(),
            "HANDOFF.s1.json.bak".to_string(),
            "HANDOFF.md".to_string(),
            format!("HANDOFF.{}.json", run('a', 161)),
            "HANDOFF.-s1.json".to_string(),
            "HANDOFF.s1_.json".to_string(),
            "HANDOFF.s 1.json".to_string(),
            "HANDOFF.latest.Coord.json".to_string(),
            "HANDOFF.latest.a--b.json".to_string(),
            format!("HANDOFF.latest.{}.json", run('a', 81)),
            "HANDOFF.claimed.coordinator.latest.json".to_string(),
            "HANDOFF.s1.JSON".to_string(),
            "HANDOFF.claimed..s1.json".to_string(),
            "HANDOFF.json.s1.json".to_string(),
            "HANDOFF.claimed.json".to_string(),
            "HANDOFF.claimed.r.s1-.json".to_string(),
            "HANDOFF.latest.-a.json".to_string(),
            "HANDOFF.s1..json".to_string(),
        ];
        for name in &refused {
            assert!(!is_keyed_handoff_name(name), "{name} should be refused");
        }
    }

    #[test]
    fn keyed_names_classify_as_upstreams_kinds() {
        let latest = |role: &str| {
            Some(KeyedHandoff::Latest {
                role_id: role.to_owned(),
            })
        };
        let rows = [
            ("HANDOFF.latest.coordinator.json", latest("coordinator")),
            ("HANDOFF.latest.json.json", latest("json")),
            ("HANDOFF.latest.a-b.json", latest("a-b")),
            ("HANDOFF.s1.json", Some(KeyedHandoff::Session)),
            ("HANDOFF.a.b.c.json", Some(KeyedHandoff::Session)),
            ("HANDOFF.Latest.json", Some(KeyedHandoff::Session)),
            (
                "HANDOFF.claimed.coordinator.s1.json",
                Some(KeyedHandoff::Claimed),
            ),
            (
                "HANDOFF.claimed.coordinator.a.b.json",
                Some(KeyedHandoff::Claimed),
            ),
            ("HANDOFF.json", None),
            ("HANDOFF.latest.json", None),
        ];
        for (name, kind) in rows {
            assert_eq!(classify_keyed_handoff_name(name), kind, "{name}");
        }
    }

    #[test]
    fn role_ids_are_lowercase_slugs_of_at_most_80() {
        for ok in ["coordinator", "a-b", &run('a', 80)] {
            assert!(is_role_id(ok), "{ok}");
        }
        for bad in ["", "a--b", "-a", "a-", "Coord", "a.b", &run('a', 81)] {
            assert!(!is_role_id(bad), "{bad}");
        }
    }

    fn touch(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn listing_keeps_only_grammar_valid_names_in_byte_order() {
        let td = tempfile::tempdir().unwrap();
        for name in [
            "HANDOFF.s2.json",
            "HANDOFF.s1.json",
            "HANDOFF.latest.reviewer.json",
            "HANDOFF.json",
            "HANDOFF.md",
            "HANDOFF.s1.json.bak",
            "handoff.s1.json",
        ] {
            touch(td.path(), name, "{}");
        }
        assert_eq!(
            keyed_handoff_names(td.path()),
            [
                "HANDOFF.latest.reviewer.json",
                "HANDOFF.s1.json",
                "HANDOFF.s2.json"
            ]
        );
    }

    #[test]
    fn listing_is_truncated_to_the_first_64_and_a_directory_uses_a_slot() {
        let td = tempfile::tempdir().unwrap();
        for i in 0..70 {
            touch(td.path(), &format!("HANDOFF.a{i:02}.json"), "{}");
        }
        let names = keyed_handoff_names(td.path());
        assert_eq!(names.len(), KEYED_HANDOFF_ENTRY_CAP);
        assert_eq!(names[0], "HANDOFF.a00.json");
        assert_eq!(names[63], "HANDOFF.a63.json");

        let td = tempfile::tempdir().unwrap();
        std::fs::create_dir(td.path().join("HANDOFF.s9.json")).unwrap();
        assert_eq!(keyed_handoff_names(td.path()), ["HANDOFF.s9.json"]);
    }

    #[test]
    fn a_missing_planning_directory_lists_nothing() {
        let td = tempfile::tempdir().unwrap();
        assert!(keyed_handoff_names(&td.path().join("nope")).is_empty());
    }

    #[test]
    fn a_body_counts_only_as_a_json_object() {
        let td = tempfile::tempdir().unwrap();
        let read = |body: &str| {
            touch(td.path(), "HANDOFF.s1.json", body);
            read_keyed_handoff(&td.path().join("HANDOFF.s1.json"))
        };
        let map = read(r#"{"next_action":"x"}"#).expect("object");
        assert_eq!(map["next_action"], "x");
        assert!(read("{}").is_some());
        for body in ["[1]", "\"x\"", "not json", "", "null"] {
            assert!(read(body).is_none(), "{body:?}");
        }
    }

    #[test]
    fn a_directory_is_refused() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path().join("HANDOFF.s1.json");
        std::fs::create_dir(&dir).unwrap();
        assert!(read_keyed_handoff(&dir).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_to_a_valid_object_is_refused() {
        let td = tempfile::tempdir().unwrap();
        touch(td.path(), "target.json", r#"{"next_action":"x"}"#);
        let link = td.path().join("HANDOFF.s1.json");
        std::os::unix::fs::symlink(td.path().join("target.json"), &link).unwrap();
        assert!(read_keyed_handoff(&link).is_none());
        assert!(read_keyed_handoff_text(&link).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_is_refused_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let td = tempfile::tempdir().unwrap();
        let fifo = td.path().join("HANDOFF.s1.json");
        mkfifo(&fifo);
        assert!(within_5s(move || read_keyed_handoff(&fifo)).is_none());
    }

    #[test]
    fn the_256_kib_cap_is_inclusive() {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("HANDOFF.s1.json");
        let object_of = |len: usize| {
            let prefix = r#"{"pad":""#;
            let suffix = r#""}"#;
            let pad = len - prefix.len() - suffix.len();
            format!("{prefix}{}{suffix}", "x".repeat(pad))
        };
        std::fs::write(&path, object_of(KEYED_HANDOFF_MAX_BYTES as usize)).unwrap();
        assert!(read_keyed_handoff(&path).is_some());
        std::fs::write(&path, object_of(KEYED_HANDOFF_MAX_BYTES as usize + 1)).unwrap();
        assert!(read_keyed_handoff(&path).is_none());
    }
}
