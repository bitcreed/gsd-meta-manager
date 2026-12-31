//! Gap rounds, outstanding dispatches and exit classification, ported from the spike-003 Python
//! tools so the measured numbers hold.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::log::LogEvent;
use crate::state_reader::disk_status::strip_project_code_prefix;
use crate::state_reader::phase_identity::{legacy_dir_token, split_canonical, IdentityContext};
use crate::state_reader::phase_num::{PhaseIdConvention, PhaseNum};

/// `gaps_found` writes of one phase less than this apart (strict `<`) are one round. Measured:
/// verifier re-writes 6.5 to 8 s; shortest real gap between rounds 534 s.
pub const COALESCE_S: f64 = 45.0;

/// One digest the counter has already observed (the `caps.gap_rounds.seen` value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeenWrite {
    pub phase: String,
    #[serde(default)]
    pub file: Option<String>,
}

/// The `caps.gap_rounds` shape of `state.json`. Fields default, so the older shape still loads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GapRoundsState {
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub seen: BTreeMap<String, SeenWrite>,
    #[serde(default)]
    pub per_phase: BTreeMap<String, u32>,
    #[serde(default)]
    pub last_write: BTreeMap<String, f64>,
    #[serde(default)]
    pub coalesced: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapKind {
    /// A digest already seen: moves neither the count nor the anchor.
    Duplicate,
    /// Within [`COALESCE_S`] of the previous write: the anchor slides, the count stays.
    Coalesced,
    /// A new round: the phase count goes up by one.
    New,
}

impl GapKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GapKind::Duplicate => "duplicate",
            GapKind::Coalesced => "coalesced",
            GapKind::New => "new",
        }
    }
}

/// Returns the kind and the phase's round count after it.
pub fn observe_gap(
    state: &mut GapRoundsState,
    phase: &str,
    ts: f64,
    digest: &str,
    file: Option<&str>,
) -> (GapKind, u32) {
    let count = state.per_phase.get(phase).copied().unwrap_or(0);
    // A digest is seen per phase: identical stubs in two phases must both count. A bare-digest key
    // from an older `state.json` still counts for its phase.
    let key = format!("{phase}:{digest}");
    if state.seen.contains_key(&key) || state.seen.get(digest).is_some_and(|w| w.phase == phase) {
        return (GapKind::Duplicate, count);
    }
    state.seen.insert(
        key,
        SeenWrite {
            phase: phase.to_owned(),
            file: file.map(str::to_owned),
        },
    );
    let prev = state.last_write.get(phase).copied();
    if let Some(prev) = prev {
        if count >= 1 && (ts - prev).abs() < COALESCE_S {
            // Sliding anchor, never moves backwards.
            state.last_write.insert(phase.to_owned(), prev.max(ts));
            *state.coalesced.entry(phase.to_owned()).or_insert(0) += 1;
            return (GapKind::Coalesced, count);
        }
    }
    state
        .last_write
        .insert(phase.to_owned(), prev.map_or(ts, |p| p.max(ts)));
    state.per_phase.insert(phase.to_owned(), count + 1);
    (GapKind::New, count + 1)
}

/// Ties go to the most recent `last_write`, then the first key in sorted order. `(None, 0)` when
/// empty.
pub fn worst_phase(state: &GapRoundsState) -> (Option<String>, u32) {
    let mut best: Option<(&String, u32, f64)> = None;
    for (phase, &count) in &state.per_phase {
        let at = state
            .last_write
            .get(phase)
            .copied()
            .unwrap_or(f64::NEG_INFINITY);
        let better = match best {
            None => true,
            Some((_, bc, bt)) => count > bc || (count == bc && at > bt),
        };
        if better {
            best = Some((phase, count, at));
        }
    }
    match best {
        Some((phase, count, _)) => (Some(phase.clone()), count),
        None => (None, 0),
    }
}

static STATUS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^status:\s*["']?([A-Za-z_]+)"#).expect("static regex"));

/// `status:` from the leading frontmatter only (before the first `\n---`); quotes allowed, lossy
/// decode, a BOM-prefixed file yields none.
pub fn fm_status(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    if !text.starts_with("---") {
        return None;
    }
    let fm = text.split("\n---").next().unwrap_or("");
    STATUS_RE.captures(fm).map(|c| c[1].to_owned())
}

/// The leading phase token without leading zeros (`01-slugify` is `1`, `12A-x` is `12A`, `notes` is
/// `None`). Numeric only; other conventions use [`phase_key_with`].
pub fn phase_key(dir_name: &str) -> Option<String> {
    let token = legacy_dir_token(dir_name)?;
    let digits = token.bytes().take_while(u8::is_ascii_digit).count();
    let zeros = token.bytes().take_while(|b| *b == b'0').count();
    // At least one digit stays: `00` is phase 0.
    Some(token[zeros.min(digits - 1)..].to_owned())
}

/// The key a `/gsd-plan-phase <key> --gaps` dispatch spells (`launcher::gate::mentions_phase`
/// matches it). Bracket uses the bare token, so milestones share a key: fail-closed.
pub fn phase_key_with(dir_name: &str, identity: &IdentityContext) -> Option<String> {
    if identity.is_bracket() {
        let id = identity.dir_phase_id(dir_name)?;
        return match split_canonical(&id) {
            Some((_, token)) => phase_key(&token),
            // A legacy-named directory of the migration window.
            None => phase_key(dir_name),
        };
    }
    if identity.is_custom() {
        if let Some(owner) = identity.dir_owner(dir_name) {
            return Some(match PhaseNum::parse(&owner) {
                Some(num) => num.to_string(),
                None => owner,
            });
        }
    }
    if identity.config.convention == PhaseIdConvention::MilestonePrefixed {
        if let Some(num) = identity
            .dir_phase_id(dir_name)
            .and_then(|id| PhaseNum::parse(&id))
        {
            return Some(num.to_string());
        }
    }
    phase_key(strip_project_code_prefix(dir_name))
}

/// `sha256(raw)` as hex, first 16 characters.
pub fn digest16(raw: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    hasher.update(raw);
    let mut out = String::with_capacity(16);
    for byte in hasher.finalize().iter().take(8) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Item states that close a dispatch (exitclass.py `DONE_STATES`).
pub const DONE_STATES: [&str; 3] = ["done", "parked", "failed"];

/// `report`, `recovered` or a terminal `status` closes all of an item's entries. `dispatch-denied`
/// cancels only the latest, with no item event in between, so it cannot hide another unreported
/// dispatch.
pub fn outstanding_dispatch(events: &[LogEvent]) -> Option<(String, usize)> {
    // (event index, item) in dispatch order.
    let mut open: Vec<(usize, &str)> = Vec::new();
    let mut last_item_event: Option<usize> = None;
    for (n, e) in events.iter().enumerate() {
        if e.item != "RUN" {
            match e.event.as_str() {
                "dispatched" => open.push((n, e.item.as_str())),
                "report" | "recovered" => open.retain(|(_, item)| *item != e.item),
                "status" if e.get("state").is_some_and(|s| DONE_STATES.contains(&s)) => {
                    open.retain(|(_, item)| *item != e.item);
                }
                _ => {}
            }
            last_item_event = Some(n);
        } else if e.event == "dispatch-denied" && open.last().map(|(i, _)| *i) == last_item_event {
            open.pop();
        }
    }
    open.last().map(|&(n, item)| (item.to_owned(), n))
}

/// How a driver exit that is neither a cap trip nor a `RUN end` is classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitClass {
    /// The process exited cleanly with a worker still outstanding.
    Stalled,
    Crashed,
}

impl ExitClass {
    pub fn as_str(self) -> &'static str {
        match self {
            ExitClass::Stalled => "stalled",
            ExitClass::Crashed => "crashed",
        }
    }
}

/// `None` keeps the status (tripped cap or `RUN end`). A clean exit with result success and a
/// dispatch outstanding is [`ExitClass::Stalled`], not crashed; else [`ExitClass::Crashed`].
pub fn classify_exit(
    rc: i32,
    tripped: bool,
    ended_by_driver: bool,
    result_ok: bool,
    outstanding: Option<&str>,
) -> Option<(ExitClass, String)> {
    if tripped || ended_by_driver {
        return None;
    }
    if let (0, true, Some(item)) = (rc, result_ok, outstanding) {
        return Some((
            ExitClass::Stalled,
            format!(
                "driver ended its turn with a worker outstanding (dispatch {item} has no \
                 report in LOG.md); the process exited cleanly, so this is not a crash"
            ),
        ));
    }
    Some((
        ExitClass::Crashed,
        format!("driver exited rc={rc} without RUN end"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driverctl::log::{epoch_seconds, parse_log};

    const T: f64 = 1_000_000.0;

    fn obs(st: &mut GapRoundsState, phase: &str, ts: f64, digest: &str) -> (GapKind, u32) {
        observe_gap(st, phase, ts, digest, None)
    }

    #[test]
    fn rounds_534_seconds_apart_stay_separate_and_drive_the_s2_predicates() {
        let mut st = GapRoundsState::default();
        let got: Vec<_> = [T, T + 534.0, T + 1068.0]
            .iter()
            .enumerate()
            .map(|(i, &t)| obs(&mut st, "1", t, &format!("d{i}")))
            .collect();
        assert_eq!(
            got,
            [(GapKind::New, 1), (GapKind::New, 2), (GapKind::New, 3)]
        );
        // Deny when n >= gl + 1, trip when n > gl + 1.
        let gl = 2;
        let preds: Vec<_> = got.iter().map(|&(_, n)| (n > gl, n > gl + 1)).collect();
        assert_eq!(preds, [(false, false), (false, false), (true, false)]);
        let four = 4;
        assert_eq!((four > gl, four > gl + 1), (true, true)); // kill only at L+2
    }

    #[test]
    fn window_boundary_is_strict_and_unrounded() {
        let mut st = GapRoundsState::default();
        assert_eq!(obs(&mut st, "1", T, "a"), (GapKind::New, 1));
        assert_eq!(obs(&mut st, "1", T + 44.9, "b"), (GapKind::Coalesced, 1));

        let mut st = GapRoundsState::default();
        assert_eq!(obs(&mut st, "1", T, "a"), (GapKind::New, 1));
        assert_eq!(obs(&mut st, "1", T + 45.0, "b"), (GapKind::New, 2));

        let mut st = GapRoundsState::default();
        assert_eq!(obs(&mut st, "1", T, "a"), (GapKind::New, 1));
        assert_eq!(obs(&mut st, "1", T + 44.999999, "b").0, GapKind::Coalesced);
    }

    #[test]
    fn sliding_anchor_makes_five_writes_20s_apart_one_round() {
        let mut st = GapRoundsState::default();
        let kinds: Vec<_> = [0.0, 20.0, 40.0, 60.0, 80.0]
            .iter()
            .enumerate()
            .map(|(i, off)| obs(&mut st, "1", T + off, &format!("d{i}")).0)
            .collect();
        assert_eq!(
            kinds,
            [
                GapKind::New,
                GapKind::Coalesced,
                GapKind::Coalesced,
                GapKind::Coalesced,
                GapKind::Coalesced
            ]
        );
        assert_eq!(st.per_phase.get("1"), Some(&1));
        assert_eq!(st.coalesced.get("1"), Some(&4));
        // 45 s after the slid anchor opens a new round, far from the first write.
        assert_eq!(obs(&mut st, "1", T + 80.0 + 45.0, "z"), (GapKind::New, 2));
    }

    #[test]
    fn duplicate_digest_leaves_count_and_anchor() {
        let mut st = GapRoundsState::default();
        obs(&mut st, "1", T, "same");
        let anchor = st.last_write["1"];
        assert_eq!(
            obs(&mut st, "1", T + 100.0, "same"),
            (GapKind::Duplicate, 1)
        );
        assert_eq!(st.last_write["1"], anchor);
        assert_eq!(st.per_phase.get("1"), Some(&1));
        assert_eq!(obs(&mut st, "1", T + 100.0, "other"), (GapKind::New, 2));
    }

    #[test]
    fn a_write_older_than_the_anchor_never_moves_it_backwards() {
        let mut st = GapRoundsState::default();
        obs(&mut st, "1", T, "a");
        // Within the window but earlier than the anchor: coalesced, anchor stays.
        assert_eq!(obs(&mut st, "1", T - 10.0, "b"), (GapKind::Coalesced, 1));
        assert_eq!(st.last_write["1"], T);
        // Far earlier than the anchor: a new round, anchor still max(prev, ts).
        assert_eq!(obs(&mut st, "1", T - 500.0, "c"), (GapKind::New, 2));
        assert_eq!(st.last_write["1"], T);
    }

    #[test]
    fn phases_count_independently() {
        let mut st = GapRoundsState::default();
        assert_eq!(obs(&mut st, "1", T, "a"), (GapKind::New, 1));
        assert_eq!(obs(&mut st, "2", T + 1.0, "b"), (GapKind::New, 1));
    }

    #[test]
    fn json_round_trip_keeps_the_window_across_a_relaunch() {
        let mut st = GapRoundsState::default();
        observe_gap(&mut st, "1", T, "a", Some("f.md"));
        let json = serde_json::to_string(&st).unwrap();
        let mut st2: GapRoundsState = serde_json::from_str(&json).unwrap();
        assert_eq!(st2, st);
        assert_eq!(obs(&mut st2, "1", T + 10.0, "b"), (GapKind::Coalesced, 1));
        assert_eq!(obs(&mut st2, "1", T + 10.0 + 600.0, "c"), (GapKind::New, 2));
        assert_eq!(obs(&mut st2, "1", T + 10.0, "b"), (GapKind::Duplicate, 2));
    }

    #[test]
    fn s2_shaped_state_without_window_fields_loads_and_counts() {
        let mut st: GapRoundsState =
            serde_json::from_str(r#"{"limit": 2, "per_phase": {}, "seen": {}}"#).unwrap();
        assert_eq!(st.limit, Some(2));
        assert_eq!(obs(&mut st, "1", T, "a"), (GapKind::New, 1));
        assert!(st.last_write.contains_key("1"));
        let bare: GapRoundsState = serde_json::from_str("{}").unwrap();
        assert_eq!(bare, GapRoundsState::default());
    }

    #[test]
    fn worst_phase_picks_the_highest_count() {
        let mut st = GapRoundsState::default();
        assert_eq!(worst_phase(&st), (None, 0));
        obs(&mut st, "1", T, "a");
        obs(&mut st, "2", T + 1.0, "b");
        obs(&mut st, "2", T + 1000.0, "c");
        assert_eq!(worst_phase(&st), (Some("2".to_owned()), 2));
    }

    #[test]
    fn worst_phase_ties_go_to_the_latest_write() {
        let mut st = GapRoundsState::default();
        obs(&mut st, "1", T + 500.0, "a");
        obs(&mut st, "2", T, "b");
        assert_eq!(worst_phase(&st), (Some("1".to_owned()), 1));
        obs(&mut st, "3", T + 900.0, "c");
        assert_eq!(worst_phase(&st), (Some("3".to_owned()), 1));
    }

    #[test]
    fn fm_status_is_quote_tolerant_and_frontmatter_only() {
        let some = |s: &str| Some(s.to_owned());
        assert_eq!(
            fm_status(b"---\nstatus: \"gaps_found\"\n---\n"),
            some("gaps_found")
        );
        assert_eq!(
            fm_status(b"---\nstatus: gaps_found\n---\nx"),
            some("gaps_found")
        );
        assert_eq!(
            fm_status(b"---\nphase: x\nstatus: 'passed'\n---\n"),
            some("passed")
        );
        assert_eq!(fm_status(b"status: gaps_found\n"), None);
        assert_eq!(fm_status(b"---\nphase: x\n---\nstatus: gaps_found\n"), None);
        assert_eq!(fm_status(b"\xff\xfe---\nstatus: gaps_found\n"), None);
        assert_eq!(fm_status(b""), None);
    }

    #[test]
    fn phase_key_drops_leading_zeros_and_keeps_a_decimal_part() {
        assert_eq!(phase_key("01-slugify").as_deref(), Some("1"));
        assert_eq!(phase_key("26.1-driver").as_deref(), Some("26.1"));
        assert_eq!(phase_key("27-driverctl").as_deref(), Some("27"));
        assert_eq!(phase_key("00-x").as_deref(), Some("0"));
        assert_eq!(phase_key("010-x").as_deref(), Some("10"));
        assert_eq!(phase_key("0.5-x").as_deref(), Some("0.5"));
        assert_eq!(phase_key("12A-x").as_deref(), Some("12A"));
        assert_eq!(phase_key("7.1.2-x").as_deref(), Some("7.1.2"));
        assert_eq!(phase_key("notes"), None);
        assert_eq!(phase_key(""), None);
    }

    /// An identity context read from a TempDir project's `.planning/`.
    fn identity_of(config: &str, roadmap: &str) -> (tempfile::TempDir, IdentityContext) {
        let td = tempfile::TempDir::new().unwrap();
        let planning = td.path().join(".planning");
        std::fs::create_dir_all(planning.join("phases")).unwrap();
        std::fs::write(planning.join("config.json"), config).unwrap();
        std::fs::write(planning.join("ROADMAP.md"), roadmap).unwrap();
        let ctx = IdentityContext::load(&planning);
        (td, ctx)
    }

    #[test]
    fn phase_key_with_legacy_answers_exactly_phase_key() {
        let (_td, ctx) = identity_of("{}", "");
        for name in [
            "01-slugify",
            "26.1-driver",
            "27-driverctl",
            "00-x",
            "010-x",
            "7.1.2-x",
            "03-01-x",
            "notes",
            "",
        ] {
            assert_eq!(phase_key_with(name, &ctx), phase_key(name), "{name}");
        }
        // A project code is not part of the key.
        assert_eq!(
            phase_key_with("CK-01-foundation", &ctx).as_deref(),
            Some("1")
        );
        assert_eq!(phase_key_with("CK-notes", &ctx), None);
    }

    #[test]
    fn phase_key_with_milestone_prefixed_keeps_the_whole_token() {
        let (_td, ctx) = identity_of(r#"{"phase_id_convention":"milestone-prefixed"}"#, "");
        assert_eq!(phase_key_with("03-01-x", &ctx).as_deref(), Some("3-01"));
        assert_eq!(phase_key_with("03-alpha", &ctx).as_deref(), Some("3"));
        assert_eq!(
            phase_key_with("14-2026-photos", &ctx).as_deref(),
            Some("14")
        );
        assert_eq!(phase_key_with("notes", &ctx), None);
    }

    #[test]
    fn phase_key_with_custom_keys_the_owning_id() {
        let roadmap = "### Phase AUTH: Login\n\n### Phase AUTH-2: Sessions\n\n### Phase 4: Four\n";
        let (_td, ctx) = identity_of(r#"{"phase_naming":"custom","project_code":"CCM"}"#, roadmap);
        assert_eq!(
            phase_key_with("CCM-AUTH-login", &ctx).as_deref(),
            Some("AUTH")
        );
        assert_eq!(
            phase_key_with("CCM-AUTH-2-x", &ctx).as_deref(),
            Some("AUTH-2")
        );
        assert_eq!(phase_key_with("CCM-ZETA-x", &ctx), None);
        // A numeric directory keeps its numeric key.
        assert_eq!(phase_key_with("04-four", &ctx).as_deref(), Some("4"));
    }

    #[test]
    fn phase_key_with_bracket_is_the_bare_token() {
        let (_td, ctx) = identity_of(
            r#"{"phase_id_convention":"bracket","project_code":"GSD"}"#,
            "",
        );
        assert_eq!(
            phase_key_with("GSD.02-05-real-work", &ctx).as_deref(),
            Some("5")
        );
        assert_eq!(phase_key_with("GSD.01-05-old", &ctx).as_deref(), Some("5"));
        assert_eq!(
            phase_key_with("GSD.02-05.03-sub", &ctx).as_deref(),
            Some("5.03")
        );
        assert_eq!(phase_key_with("GSD.2-07-bad", &ctx), None);
        // A legacy-named directory of the migration window.
        assert_eq!(phase_key_with("12-legacy", &ctx).as_deref(), Some("12"));
        assert_eq!(phase_key_with("notes", &ctx), None);
    }

    // `launcher::gate` is compiled on Linux and macOS only.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_new_keys_match_the_commands_the_router_spells() {
        use crate::launcher::gate::mentions_phase;
        assert!(mentions_phase("/gsd-plan-phase AUTH --gaps", "AUTH"));
        assert!(mentions_phase("/gsd-plan-phase 05 --gaps", "5"));
        assert!(mentions_phase("/gsd-plan-phase 03-01 --gaps", "3-01"));
    }

    #[test]
    fn digest16_is_the_first_16_hex_of_sha256() {
        assert_eq!(digest16(b""), "e3b0c44298fc1c14");
        assert_eq!(digest16(b"abc"), "ba7816bf8f01cfea");
    }

    const RUN1_LOG: &str = include_str!("../../tests/fixtures/driverctl/spike003/run1/LOG.md");
    const R261A_STATE: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261a/state.json");

    #[test]
    fn run1_replay_coalesces_the_sed_rewrite() {
        let events = parse_log(RUN1_LOG);
        let gap_events: Vec<_> = events
            .iter()
            .filter(|e| e.item == "RUN" && e.event == "gap-observed" && e.get("phase") == Some("1"))
            .collect();
        let old: Vec<u32> = gap_events
            .iter()
            .map(|e| e.get("count").unwrap().parse().unwrap())
            .collect();

        let mut st = GapRoundsState::default();
        let mut new = Vec::new();
        let mut coalesced = 0;
        for (n, e) in gap_events.iter().enumerate() {
            let ts = epoch_seconds(&e.at).expect("fixture timestamp");
            match observe_gap(&mut st, "1", ts, &format!("obs{n}"), e.get("file")) {
                (GapKind::New, k) => new.push(k),
                (GapKind::Coalesced, _) => coalesced += 1,
                (GapKind::Duplicate, _) => {}
            }
        }
        assert_eq!(old, [1, 2, 3]);
        assert_eq!(new, [1, 2]);
        assert_eq!(coalesced, 1);
    }

    #[test]
    fn wr07_identical_bytes_in_two_phases_are_two_rounds() {
        let mut st = GapRoundsState::default();
        // Phase 1 and phase 2 each carry the same stub, far apart in time.
        assert_eq!(
            observe_gap(&mut st, "1", 1000.0, "stubdigest", Some("a")),
            (GapKind::New, 1)
        );
        assert_eq!(
            observe_gap(&mut st, "2", 2000.0, "stubdigest", Some("b")),
            (GapKind::New, 1),
            "phase 2's round must not collapse into phase 1's"
        );
        // Re-scanning both on the next tick moves nothing, in either order.
        assert_eq!(
            observe_gap(&mut st, "1", 1000.0, "stubdigest", Some("a")),
            (GapKind::Duplicate, 1)
        );
        assert_eq!(
            observe_gap(&mut st, "2", 2000.0, "stubdigest", Some("b")),
            (GapKind::Duplicate, 1)
        );
        assert_eq!(st.per_phase.get("1"), Some(&1));
        assert_eq!(st.per_phase.get("2"), Some(&1));
    }

    #[test]
    fn wr07_a_spike_layout_seen_key_is_still_a_duplicate_for_its_phase() {
        let mut st: GapRoundsState = serde_json::from_str(
            r#"{"per_phase":{"1":1},"seen":{"abc":{"phase":"1","file":"f"}}}"#,
        )
        .unwrap();
        assert_eq!(
            observe_gap(&mut st, "1", 5000.0, "abc", Some("f")),
            (GapKind::Duplicate, 1)
        );
        // The same digest under another phase is a fresh observation.
        assert_eq!(
            observe_gap(&mut st, "2", 5000.0, "abc", Some("g")),
            (GapKind::New, 1)
        );
    }

    #[test]
    fn r261a_state_shape_loads() {
        let doc: serde_json::Value = serde_json::from_str(R261A_STATE).unwrap();
        let gap = doc["caps"]["gap_rounds"].clone();
        let st: GapRoundsState = serde_json::from_value(gap).unwrap();
        assert_eq!(st.limit, Some(2));
        assert_eq!(st.per_phase, BTreeMap::from([("1".to_owned(), 3)]));
        assert_eq!(st.coalesced, BTreeMap::from([("1".to_owned(), 2)]));
        assert_eq!(st.seen.len(), 5);
        assert_eq!(st.last_write["1"], 1792290232.7904544);
        assert_eq!(
            st.seen["06110c788ecfe659"].file.as_deref(),
            Some(".planning/phases/01-slugify/01-VERIFICATION.md")
        );

        let back = serde_json::to_value(&st).unwrap();
        let keys: std::collections::BTreeSet<String> =
            back.as_object().unwrap().keys().cloned().collect();
        let want: std::collections::BTreeSet<String> =
            ["limit", "seen", "per_phase", "last_write", "coalesced"]
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        assert_eq!(keys, want);
        let again: GapRoundsState = serde_json::from_value(back).unwrap();
        assert_eq!(again, st);
    }

    fn ev(item: &str, event: &str, kv: &[(&str, &str)]) -> LogEvent {
        LogEvent {
            at: "2026-10-17T03:00:00Z".to_owned(),
            item: item.to_owned(),
            event: event.to_owned(),
            kv: kv
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            detail: Vec::new(),
        }
    }

    fn dispatched(item: &str) -> LogEvent {
        ev(item, "dispatched", &[("step", "s")])
    }

    fn denied() -> LogEvent {
        ev("RUN", "dispatch-denied", &[("reason", "x")])
    }

    fn item_of(events: &[LogEvent]) -> Option<String> {
        outstanding_dispatch(events).map(|(item, _)| item)
    }

    fn open(item: &str, n: usize) -> Option<(String, usize)> {
        Some((item.to_owned(), n))
    }

    #[test]
    fn outstanding_item_open_and_close_rules() {
        let d = dispatched("I-01");
        assert_eq!(item_of(std::slice::from_ref(&d)).as_deref(), Some("I-01"));
        let close = |e: LogEvent| item_of(&[d.clone(), e]);
        assert_eq!(close(ev("I-01", "report", &[("status", "done")])), None);
        assert_eq!(close(ev("I-01", "status", &[("state", "done")])), None);
        assert_eq!(close(ev("I-01", "status", &[("state", "parked")])), None);
        assert_eq!(close(ev("I-01", "status", &[("state", "failed")])), None);
        assert_eq!(
            close(ev("I-01", "status", &[("state", "running")])).as_deref(),
            Some("I-01")
        );
        assert_eq!(close(ev("I-01", "recovered", &[("action", "park")])), None);
        assert_eq!(close(denied()), None);
    }

    #[test]
    fn denial_before_the_dispatch_does_not_cancel_it() {
        assert_eq!(
            item_of(&[denied(), dispatched("I-01")]).as_deref(),
            Some("I-01")
        );
    }

    #[test]
    fn a_redispatch_reopens_and_the_latest_dispatch_wins() {
        let d = dispatched("I-01");
        let rep = ev("I-01", "report", &[("status", "done")]);
        assert_eq!(
            item_of(&[d.clone(), rep, dispatched("I-01")]).as_deref(),
            Some("I-01")
        );
        assert_eq!(
            outstanding_dispatch(&[d, dispatched("I-02")]),
            open("I-02", 1)
        );
    }

    #[test]
    fn empty_event_list_has_nothing_outstanding() {
        assert_eq!(outstanding_dispatch(&[]), None);
    }

    #[test]
    fn wr01_a_denial_cancels_only_its_own_immediately_preceding_dispatch() {
        let d = dispatched("I-01");
        let d2 = ev("I-01", "dispatched", &[("step", "s2")]);
        // (a) two dispatches of one item, one denial: the first stays open.
        assert_eq!(
            outstanding_dispatch(&[d.clone(), d2.clone(), denied()]),
            open("I-01", 0)
        );
        // (b) one dispatch, one denial: nothing outstanding.
        assert_eq!(outstanding_dispatch(&[d.clone(), denied()]), None);
        // (c) a denial cannot hide a different item's unreported dispatch.
        assert_eq!(
            outstanding_dispatch(&[d.clone(), dispatched("I-02"), denied()]),
            open("I-01", 0)
        );
        // (d) a RUN-level line between dispatch and denial does not shield the denial.
        assert_eq!(
            outstanding_dispatch(&[
                d.clone(),
                ev("RUN", "gap-observed", &[("n", "1")]),
                denied()
            ]),
            None
        );
        // (e) a report closes the dispatch.
        assert_eq!(
            outstanding_dispatch(&[d.clone(), ev("I-01", "report", &[("status", "done")])]),
            None
        );
        // (f) report, re-dispatch, denial, re-dispatch: the last dispatch is the open one.
        assert_eq!(
            outstanding_dispatch(&[
                d.clone(),
                ev("I-01", "report", &[("status", "done")]),
                d2,
                denied(),
                ev("I-01", "dispatched", &[("step", "s3")]),
            ]),
            open("I-01", 4)
        );
        // An item-level event between the dispatch and the denial protects the dispatch.
        assert_eq!(
            outstanding_dispatch(&[d, ev("I-01", "status", &[("state", "running")]), denied()]),
            open("I-01", 0)
        );
    }

    #[test]
    fn classify_exit_matrix() {
        let class = |r: Option<(ExitClass, String)>| r.map(|(c, _)| c);
        // A tripped cap or a driver-logged `RUN end` keeps the existing status.
        assert_eq!(classify_exit(0, true, false, true, Some("I-01")), None);
        assert_eq!(classify_exit(0, false, true, true, None), None);
        assert_eq!(classify_exit(1, true, true, false, None), None);
        // Clean exit, result success, dispatch outstanding: stalled, naming the item.
        let (c, reason) = classify_exit(0, false, false, true, Some("I-01")).unwrap();
        assert_eq!(c, ExitClass::Stalled);
        assert_eq!(
            reason,
            "driver ended its turn with a worker outstanding (dispatch I-01 has no report in \
             LOG.md); the process exited cleanly, so this is not a crash"
        );
        // Everything else is a crash.
        let (c, reason) = classify_exit(0, false, false, false, Some("I-01")).unwrap();
        assert_eq!(c, ExitClass::Crashed);
        assert_eq!(reason, "driver exited rc=0 without RUN end");
        assert_eq!(
            class(classify_exit(1, false, false, true, Some("I-01"))),
            Some(ExitClass::Crashed)
        );
        assert_eq!(
            class(classify_exit(0, false, false, true, None)),
            Some(ExitClass::Crashed)
        );
        assert_eq!(
            class(classify_exit(-9, false, false, true, Some("I-01"))),
            Some(ExitClass::Crashed)
        );
        assert_eq!(
            classify_exit(137, false, false, true, None).unwrap().1,
            "driver exited rc=137 without RUN end"
        );
        assert_eq!(ExitClass::Stalled.as_str(), "stalled");
        assert_eq!(ExitClass::Crashed.as_str(), "crashed");
    }

    const RUN1B_LOG: &str = include_str!("../../tests/fixtures/driverctl/spike003/run1b/LOG.md");
    const RUN1B_RES: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/run1b/launcher-result-1.json");
    const RUN1_RES: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/run1/launcher-result-1.json");
    const R261A_LOG: &str = include_str!("../../tests/fixtures/driverctl/spike003/r261a/LOG.md");
    const R261A_RES: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261a/launcher-result-1.json");
    const R261_RUN2_LOG: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261-run2/LOG.md");
    const R261_RUN2_RES: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261-run2/launcher-result-1.json");
    const R261_L8_LOG: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261-l8/LOG.md");
    const R261_L8_RES: &str =
        include_str!("../../tests/fixtures/driverctl/spike003/r261-l8/launcher-result-1.json");

    /// `exitclass.py replay` without a stream skeleton: (EXIT_CLASS, OUTSTANDING, RESULT_OK).
    fn exit_class_replay(
        log_text: &str,
        launcher_result: &serde_json::Value,
    ) -> (String, Option<String>, bool) {
        let events = parse_log(log_text);
        let recorded = launcher_result["status"].as_str().unwrap_or("").to_owned();
        let tripped = launcher_result.get("tripped").is_some_and(|t| {
            !(t.is_null() || t.as_bool() == Some(false) || t.as_str() == Some(""))
        });
        let result_ok = launcher_result["cost"]["subtype"].as_str() == Some("success");
        let ended = events.iter().any(|e| e.item == "RUN" && e.event == "end");
        if ended || tripped {
            return (recorded, None, result_ok);
        }
        let item = outstanding_dispatch(&events).map(|(i, _)| i);
        let rc = launcher_result["rc"].as_i64().unwrap() as i32;
        let verdict = classify_exit(rc, false, false, result_ok, item.as_deref());
        let status = verdict.map_or(recorded, |(c, _)| c.as_str().to_owned());
        (status, item, result_ok)
    }

    fn replay(log: &str, res: &str) -> (String, Option<String>, bool) {
        exit_class_replay(log, &serde_json::from_str(res).unwrap())
    }

    #[test]
    fn run1b_replay_classifies_stalled_with_i01_outstanding() {
        let (class, item, ok) = replay(RUN1B_LOG, RUN1B_RES);
        assert_eq!(class, "stalled");
        assert_eq!(item.as_deref(), Some("I-01"));
        assert!(ok);
    }

    #[test]
    fn run1_replay_keeps_the_recorded_parked_status() {
        let run1_log = include_str!("../../tests/fixtures/driverctl/spike003/run1/LOG.md");
        assert_eq!(replay(run1_log, RUN1_RES).0, "parked");
    }

    #[test]
    fn r261a_r261_run2_and_r261_l8_replays_keep_their_recorded_status() {
        assert_eq!(replay(R261A_LOG, R261A_RES).0, "parked");
        assert_eq!(replay(R261_RUN2_LOG, R261_RUN2_RES).0, "done");
        assert_eq!(replay(R261_L8_LOG, R261_L8_RES).0, "stopped");
    }

    #[test]
    fn run1b_shape_controls_are_never_stalled() {
        let base: serde_json::Value = serde_json::from_str(RUN1B_RES).unwrap();
        let with = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut v = base.clone();
            f(&mut v);
            v
        };
        // rc != 0
        let v = with(&|v| v["rc"] = serde_json::json!(1));
        assert_eq!(exit_class_replay(RUN1B_LOG, &v).0, "crashed");
        // a tripped cap keeps the recorded status
        let v = with(&|v| v["tripped"] = serde_json::json!("gap_rounds"));
        assert_eq!(
            exit_class_replay(RUN1B_LOG, &v).0,
            base["status"].as_str().unwrap()
        );
        // the worker reported after all
        let reported = format!("{RUN1B_LOG}- 2026-10-17T03:07:00Z | I-01 | report | status=done\n");
        let (class, item, _) = exit_class_replay(&reported, &base);
        assert_eq!((class.as_str(), item), ("crashed", None));
        // the last dispatch was denied
        let denied_log =
            format!("{RUN1B_LOG}- 2026-10-17T03:07:00Z | RUN | dispatch-denied | reason=x\n");
        assert_eq!(exit_class_replay(&denied_log, &base).0, "crashed");
        // the stream did not end in success
        let v = with(&|v| v["cost"]["subtype"] = serde_json::json!("error_max_turns"));
        let (class, _, ok) = exit_class_replay(RUN1B_LOG, &v);
        assert_eq!((class.as_str(), ok), ("crashed", false));
    }
}
