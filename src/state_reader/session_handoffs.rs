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
//! - Autopause records (gsd-core v1.25.0, ADR-7025; quick task 261212-fpy): the
//!   resume hook (`hooks/gsd-resume-hook.js`) renames a `latest` slot to
//!   `HANDOFF.claimed.<role>.<session>.json`, runs `state session-resume` (which
//!   removes that claimed file), removes `.continue-here.latest.<role>.md`, and on
//!   failure leaves the claimed file behind, so a completed resume leaves no
//!   handoff here and a failed one shows `claimed by another session`. While a
//!   `/clear` is in flight, `.planning/autopause/pending.<pid>.json` (at most
//!   4096 bytes, fields `role_id` and `created_at`, fresh for
//!   `autopause.pending_ttl_minutes`, default 30) names the role whose handoff the
//!   hook is about to take: [`autopause_pending_records`] reads those two fields
//!   and no other. `pending.<pid>.claimed.json`, `resumed.<pid>.json`,
//!   `request.<pid>.json` and `requested.<session>.json` are not read. No record
//!   holds a command string.

use std::path::Path;

use chrono::{DateTime, Utc};

/// The most keyed handoff names read per parse (`HANDOFF_ENTRY_CAP`,
/// `hooks/gsd-statusline.js:90`).
pub(crate) const KEYED_HANDOFF_ENTRY_CAP: usize = 64;

/// The largest keyed handoff body read (`HANDOFF_MAX_BYTES`,
/// `session-store.cts:28`).
pub(crate) const KEYED_HANDOFF_MAX_BYTES: u64 = 256 * 1024;

/// The largest autopause record read (ADR-7025's record cap).
pub(crate) const AUTOPAUSE_RECORD_MAX_BYTES: u64 = 4096;

/// The most `pending.<pid>.json` names read per parse. Inferred (I-fpy-8): it
/// mirrors [`KEYED_HANDOFF_ENTRY_CAP`], so a hostile directory costs the same.
pub(crate) const AUTOPAUSE_PENDING_ENTRY_CAP: usize = 64;

/// How long a pending record is fresh, in minutes: upstream's default
/// `autopause.pending_ttl_minutes`. The configured value is not read (I-fpy-7).
pub(crate) const AUTOPAUSE_PENDING_TTL_MINUTES: i64 = 30;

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

/// One `.planning/autopause/pending.<pid>.json`: the only two fields gsdmm
/// reads out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AutopausePending {
    /// The record's file name (`pending.<pid>.json`), built from a validated
    /// grammar, safe to join under `.planning/autopause/`.
    pub name: String,
    /// The role whose handoff the resume hook is about to take.
    pub role_id: String,
    /// When the record was created (RFC 3339 `created_at`).
    pub created_at: DateTime<Utc>,
}

/// Whether `name` is `pending.<pid>.json` with a positive decimal pid and no
/// leading zero. `pending.<pid>.claimed.json` is a different record and is not.
fn is_autopause_pending_name(name: &str) -> bool {
    let Some(pid) = name
        .strip_prefix("pending.")
        .and_then(|rest| rest.strip_suffix(".json"))
    else {
        return false;
    };
    !pid.starts_with('0') && pid.bytes().all(|b| b.is_ascii_digit()) && pid.parse::<u64>().is_ok()
}

/// Whether `path` is a directory itself, not a symlink to one (upstream
/// `stateDirIsPlain`).
fn is_plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The fresh-or-stale pending autopause records of `planning_dir`
/// (`.planning/autopause/pending.<pid>.json`, gsd-core ADR-7025), in byte order,
/// at most the first [`AUTOPAUSE_PENDING_ENTRY_CAP`] names.
///
/// Read-only and bounded, every refusal is data and never an error: a
/// `.planning` or `.planning/autopause` that is not a plain directory gives
/// nothing; an entry must be a regular non-symlink file of at most
/// [`AUTOPAUSE_RECORD_MAX_BYTES`] holding a JSON object whose `role_id` is a role
/// id and whose `created_at` is an RFC 3339 time. Only those two fields are read.
/// Freshness is not decided here: the caller compares `created_at` with its own
/// clock. The `lstat`-then-open race is accepted as T-89h-01 was.
pub(crate) fn autopause_pending_records(planning_dir: &Path) -> Vec<AutopausePending> {
    if !is_plain_dir(planning_dir) {
        return Vec::new();
    }
    let dir = planning_dir.join("autopause");
    if !is_plain_dir(&dir) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_autopause_pending_name(name))
        .collect();
    names.sort();
    names.truncate(AUTOPAUSE_PENDING_ENTRY_CAP);
    names
        .into_iter()
        .filter_map(|name| {
            let (role_id, created_at) = read_autopause_pending(&dir.join(&name))?;
            Some(AutopausePending {
                name,
                role_id,
                created_at,
            })
        })
        .collect()
}

/// `(role_id, created_at)` of one pending record, `None` when it is refused.
fn read_autopause_pending(path: &Path) -> Option<(String, DateTime<Utc>)> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > AUTOPAUSE_RECORD_MAX_BYTES {
        return None;
    }
    let text = super::disk_status::read_text_file(path).ok()?;
    if text.len() as u64 > AUTOPAUSE_RECORD_MAX_BYTES {
        return None;
    }
    let serde_json::Value::Object(map) = serde_json::from_str::<serde_json::Value>(&text).ok()?
    else {
        return None;
    };
    let role_id = map.get("role_id")?.as_str().filter(|r| is_role_id(r))?;
    let created_at = DateTime::parse_from_rfc3339(map.get("created_at")?.as_str()?)
        .ok()?
        .with_timezone(&Utc);
    Some((role_id.to_owned(), created_at))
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

    // ---- autopause pending records (gsd-core v1.25.0, ADR-7025) ----

    fn pending_project() -> (tempfile::TempDir, std::path::PathBuf) {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        std::fs::create_dir_all(planning.join("autopause")).unwrap();
        (td, planning)
    }

    fn pending_body(role: &str, created: &str) -> String {
        format!(
            r#"{{"host_pid":4242,"host_started_at":"x","old_session_id":"s0","role_id":"{role}","handoff":"HANDOFF.latest.{role}.json","created_at":"{created}"}}"#
        )
    }

    const T0: &str = "2026-12-12T10:00:00.000Z";

    #[test]
    fn pending_records_list_only_the_pending_name_grammar() {
        let (_td, planning) = pending_project();
        let auto = planning.join("autopause");
        touch(&auto, "pending.4242.json", &pending_body("coordinator", T0));
        for other in [
            "pending.4242.claimed.json",
            "resumed.4242.json",
            "request.4242.json",
            "request.4242.done.json",
            "requested.s1.json",
            "pending.0042.json",
            "pending.0.json",
            "pending.x.json",
            "pending..json",
            "pending.99999999999999999999999.json",
        ] {
            touch(&auto, other, &pending_body("coordinator", T0));
        }
        let records = autopause_pending_records(&planning);
        assert_eq!(records.len(), 1, "{records:?}");
        assert_eq!(records[0].name, "pending.4242.json");
        assert_eq!(records[0].role_id, "coordinator");
        assert_eq!(
            records[0].created_at,
            DateTime::parse_from_rfc3339(T0)
                .unwrap()
                .with_timezone(&Utc)
        );
    }

    #[test]
    fn pending_records_refuse_bad_bodies_as_data() {
        let (_td, planning) = pending_project();
        let auto = planning.join("autopause");
        touch(&auto, "pending.1.json", &pending_body("Bad Role", T0));
        touch(
            &auto,
            "pending.2.json",
            &pending_body("coordinator", "not a time"),
        );
        touch(&auto, "pending.3.json", r#"{"role_id":"coordinator"}"#);
        touch(&auto, "pending.4.json", "[1]");
        touch(&auto, "pending.5.json", "garbage");
        touch(
            &auto,
            "pending.6.json",
            r#"{"created_at":"2026-12-12T10:00:00Z"}"#,
        );
        touch(&auto, "pending.7.json", &pending_body("a--b", T0));
        // One byte over the 4096 cap, and exactly at it.
        let pad = |len: usize| {
            let head = format!(r#"{{"role_id":"coordinator","created_at":"{T0}","pad":""#);
            let fill = len - head.len() - 2;
            format!("{head}{}\"}}", "x".repeat(fill))
        };
        touch(&auto, "pending.8.json", &pad(4097));
        touch(&auto, "pending.9.json", &pad(4096));
        let names: Vec<String> = autopause_pending_records(&planning)
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["pending.9.json"]);
    }

    #[test]
    fn pending_records_read_no_field_but_role_and_time() {
        // A hostile `handoff` / command field is not carried anywhere: the
        // struct holds a name, a role and a time.
        let (_td, planning) = pending_project();
        touch(
            &planning.join("autopause"),
            "pending.7.json",
            &format!(
                r#"{{"role_id":"coordinator","created_at":"{T0}","command":"rm -rf /","handoff":"x"}}"#
            ),
        );
        let records = autopause_pending_records(&planning);
        assert_eq!(records.len(), 1);
        let shown = format!("{records:?}");
        assert!(!shown.contains("rm -rf"), "{shown}");
    }

    #[test]
    fn pending_records_are_capped_at_64_names_in_byte_order() {
        let (_td, planning) = pending_project();
        let auto = planning.join("autopause");
        for pid in 1..=70u32 {
            touch(
                &auto,
                &format!("pending.{pid}.json"),
                &pending_body("coordinator", T0),
            );
        }
        let records = autopause_pending_records(&planning);
        assert_eq!(records.len(), AUTOPAUSE_PENDING_ENTRY_CAP);
        // Byte order: `pending.1.json` < `pending.10.json` < ... < `pending.19.json`
        // < `pending.2.json`; the 65th name in that order is never read.
        let mut all: Vec<String> = (1..=70u32).map(|p| format!("pending.{p}.json")).collect();
        all.sort();
        assert_eq!(records[63].name, all[63]);
        assert!(!records.iter().any(|r| r.name == all[64]));
    }

    #[cfg(unix)]
    #[test]
    fn pending_records_refuse_symlinks_and_non_plain_directories() {
        let (td, planning) = pending_project();
        let auto = planning.join("autopause");
        touch(
            td.path(),
            "elsewhere.json",
            &pending_body("coordinator", T0),
        );
        std::os::unix::fs::symlink(
            td.path().join("elsewhere.json"),
            auto.join("pending.5.json"),
        )
        .unwrap();
        assert!(
            autopause_pending_records(&planning).is_empty(),
            "a symlinked record"
        );

        // A symlinked `autopause` directory.
        let real = td.path().join("real-autopause");
        std::fs::create_dir(&real).unwrap();
        touch(&real, "pending.5.json", &pending_body("coordinator", T0));
        let (_td2, planning2) = pending_project();
        std::fs::remove_dir_all(planning2.join("autopause")).unwrap();
        std::os::unix::fs::symlink(&real, planning2.join("autopause")).unwrap();
        assert!(
            autopause_pending_records(&planning2).is_empty(),
            "a symlinked dir"
        );

        // A symlinked `.planning`.
        let td3 = tempfile::tempdir().unwrap();
        let link = td3.path().join(".planning");
        let target = td.path().join("planning-target");
        std::fs::create_dir_all(target.join("autopause")).unwrap();
        touch(
            &target.join("autopause"),
            "pending.5.json",
            &pending_body("coordinator", T0),
        );
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(
            autopause_pending_records(&link).is_empty(),
            "a symlinked .planning"
        );
    }

    #[test]
    fn a_missing_autopause_directory_or_a_file_in_its_place_gives_nothing() {
        let td = tempfile::tempdir().unwrap();
        let planning = td.path().join(".planning");
        std::fs::create_dir(&planning).unwrap();
        assert!(autopause_pending_records(&planning).is_empty());
        touch(&planning, "autopause", "x");
        assert!(autopause_pending_records(&planning).is_empty());
        assert!(autopause_pending_records(&td.path().join("nope")).is_empty());
    }

    #[test]
    fn keyed_handoff_names_never_list_autopause_records() {
        let (_td, planning) = pending_project();
        touch(&planning.join("autopause"), "pending.4242.json", "{}");
        touch(&planning, "HANDOFF.latest.coordinator.json", "{}");
        assert_eq!(
            keyed_handoff_names(&planning),
            ["HANDOFF.latest.coordinator.json"]
        );
    }
}
