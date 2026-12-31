//! Classifies one retained `rate_limit_event`; no I/O, no clock. The payload is untrusted: tolerant
//! parsing, string matches with a fallback (the CLI adds values on patch releases).
//! Never read from the agent's prose, and never show `total_cost_usd` as a cost: under subscription
//! auth it is notional.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::Value;

/// The stream event's field carrying the quota object.
pub const RATE_LIMIT_INFO_FIELD: &str = "rate_limit_info";

pub const STATUS_FIELD: &str = "status";

pub const RATE_LIMIT_TYPE_FIELD: &str = "rateLimitType";

/// Unix epoch seconds.
pub const RESETS_AT_FIELD: &str = "resetsAt";

/// `allowed` and `allowed_warning` deliberately have no constants: every other value does not park,
/// and a list would drift from the CLI.
pub const STATUS_REJECTED: &str = "rejected";

/// Verbatim from the 2.1.235 binary's string table.
pub const WINDOW_FIVE_HOUR: &str = "five_hour";
pub const WINDOW_SEVEN_DAY: &str = "seven_day";
pub const WINDOW_SEVEN_DAY_OPUS: &str = "seven_day_opus";
pub const WINDOW_SEVEN_DAY_SONNET: &str = "seven_day_sonnet";
pub const WINDOW_SEVEN_DAY_OVERAGE_INCLUDED: &str = "seven_day_overage_included";

/// A word rather than an omission, so a record without a window is distinct from one that never
/// recorded it.
pub const UNKNOWN: &str = "unknown";

/// About 30 days ahead. That `resetsAt` is seconds is only inferred; were it milliseconds, a reset
/// would read some 56,000 years out. Both windows are at most seven days.
pub const RESET_SANITY_WINDOW_SECS: i64 = 30 * 24 * 60 * 60;

/// Clock skew only: a reset further in the past is corrupted or stale, and would name a time
/// already gone.
pub const RESET_MAX_SKEW_BEHIND_SECS: i64 = 5 * 60;

/// The window string is untrusted and the journal lands in `.planning/`, which users commit: bound
/// it where rendered; the type keeps it verbatim.
pub const MAX_OBSERVED_WINDOW_CHARS: usize = 64;

/// See [`terminal_reason_names_a_rate_limit`] for why not the broader `api_error` prefix.
pub const RATE_LIMIT_TERMINAL_MARKER: &str = "rate_limit";

/// The seven-day variants share one arm: the user needs how long the wait is, and only five-hour
/// differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaWindow {
    FiveHour,
    /// `seven_day` and its three model- and overage-specific siblings.
    SevenDay,
    /// An unrecognized value, verbatim; `None` is an absent, non-object or type-less payload.
    Unknown(Option<String>),
}

impl QuotaWindow {
    /// Bounded and control-character-free; see [`MAX_OBSERVED_WINDOW_CHARS`].
    pub fn detail(&self) -> String {
        match self {
            QuotaWindow::FiveHour => WINDOW_FIVE_HOUR.to_string(),
            QuotaWindow::SevenDay => WINDOW_SEVEN_DAY.to_string(),
            QuotaWindow::Unknown(None) => UNKNOWN.to_string(),
            QuotaWindow::Unknown(Some(observed)) => {
                format!("{UNKNOWN}({})", sanitize_observed(observed))
            }
        }
    }
}

/// What [`classify`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaVerdict {
    /// Also the answer for `allowed_warning` and malformed payloads: successful runs carry these
    /// events, so keying on presence would park healthy runs.
    Allowed,
    /// The transport reported `rejected`. The run parks.
    Rejected {
        window: QuotaWindow,
        /// When it resets, when that could be established and trusted.
        resets_at: Option<DateTime<Utc>>,
    },
}

/// The `rate_limit_info` object of `event`, if there is one and it is an object.
fn info(event: Option<&Value>) -> Option<&Value> {
    event
        .and_then(|event| event.get(RATE_LIMIT_INFO_FIELD))
        .filter(|info| info.is_object())
}

fn sanitize_observed(observed: &str) -> String {
    let mut rendered: String = observed
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_OBSERVED_WINDOW_CHARS)
        .collect();
    if observed.chars().filter(|c| !c.is_control()).count() > MAX_OBSERVED_WINDOW_CHARS {
        rendered.push_str("...");
    }
    rendered
}

/// Never panics: an absent or malformed event is [`QuotaWindow::Unknown`], not a guess.
pub fn window(event: Option<&Value>) -> QuotaWindow {
    let Some(info) = info(event) else {
        return QuotaWindow::Unknown(None);
    };

    match info.get(RATE_LIMIT_TYPE_FIELD).and_then(Value::as_str) {
        Some(WINDOW_FIVE_HOUR) => QuotaWindow::FiveHour,
        Some(
            WINDOW_SEVEN_DAY
            | WINDOW_SEVEN_DAY_OPUS
            | WINDOW_SEVEN_DAY_SONNET
            | WINDOW_SEVEN_DAY_OVERAGE_INCLUDED,
        ) => QuotaWindow::SevenDay,
        Some(observed) => QuotaWindow::Unknown(Some(observed.to_string())),
        None => QuotaWindow::Unknown(None),
    }
}

/// Integers only. Bounded asymmetrically: [`RESET_SANITY_WINDOW_SECS`] ahead, clock skew
/// ([`RESET_MAX_SKEW_BEHIND_SECS`]) behind. Display only.
pub fn reset_time(event: Option<&Value>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let secs = info(event)?.get(RESETS_AT_FIELD)?.as_i64()?;
    // Construct before bounding: a value `from_timestamp` refuses is unknown, not compared.
    let resets_at = DateTime::from_timestamp(secs, 0)?;
    // `saturating_sub`: the constructor admits instants far enough out that the difference may not
    // fit.
    let ahead = resets_at.timestamp().saturating_sub(now.timestamp());
    (-RESET_MAX_SKEW_BEHIND_SECS..=RESET_SANITY_WINDOW_SECS)
        .contains(&ahead)
        .then_some(resets_at)
}

/// Split from [`classify`] so the drain loop can latch a rejection without a clock: keeping only
/// the latest event would let another window's `allowed` hide it.
pub fn is_rejection(event: Option<&Value>) -> bool {
    info(event)
        .and_then(|payload| payload.get(STATUS_FIELD))
        .and_then(Value::as_str)
        == Some(STATUS_REJECTED)
}

/// Only `rejected` parks (see [`QuotaVerdict::Allowed`]). `now` comes from the caller.
pub fn classify(event: Option<&Value>, now: DateTime<Utc>) -> QuotaVerdict {
    if !is_rejection(event) {
        return QuotaVerdict::Allowed;
    }

    QuotaVerdict::Rejected {
        window: window(event),
        resets_at: reset_time(event, now),
    }
}

/// For a rejection that arrives only on the failure envelope. `contains("rate_limit")`, not the
/// `api_error` prefix, which would report an overload or a 500 as quota exhaustion.
pub fn terminal_reason_names_a_rate_limit(terminal_reason: Option<&str>) -> bool {
    terminal_reason.is_some_and(|reason| reason.contains(RATE_LIMIT_TERMINAL_MARKER))
}

/// The window and reset time; never a dollar figure, which under subscription auth is not what the
/// run cost.
pub fn park_detail(window: &QuotaWindow, resets_at: Option<DateTime<Utc>>) -> String {
    let resets = match resets_at {
        Some(at) => at.to_rfc3339_opts(SecondsFormat::Secs, true),
        None => UNKNOWN.to_string(),
    };
    format!("window={} resets_at={resets}", window.detail())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A real capture with `status: "allowed"` on a successful run.
    const T01: &str = include_str!("../../tests/fixtures/transcripts/01-success-textonly.ndjson");
    /// The committed capture carrying `status: "allowed_warning"` at 25%
    /// utilization on a `seven_day` window.
    const T08: &str =
        include_str!("../../tests/fixtures/transcripts/08-tooluse-queued-two-turns.ndjson");
    /// Synthesized: capturing a real `rejected` event would burn the quota it describes.
    const T09: &str =
        include_str!("../../tests/fixtures/transcripts/09-rate-limit-rejected.ndjson");

    fn is_rate_limit_line(line: &str) -> bool {
        line.contains(r#""type":"rate_limit_event""#)
    }

    /// Every `rate_limit_event` line of `transcript`, as the launcher retains it.
    fn events(transcript: &str) -> Vec<Value> {
        transcript
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("a transcript line is JSON"))
            .filter(|value| value["type"] == "rate_limit_event")
            .collect()
    }

    /// The one `rate_limit_event` payload in `transcript`.
    fn only_event(transcript: &str) -> Value {
        let mut found = events(transcript);
        assert_eq!(
            found.len(),
            1,
            "the fixtures this module drives from carry exactly one rate-limit \
             event; a second would make 'the retained payload' ambiguous"
        );
        found.remove(0)
    }

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(secs, 0).expect("the test's own instants are representable")
    }

    /// A synthetic event carrying `info` as its `rate_limit_info`.
    fn event(info: Value) -> Value {
        json!({ "rate_limit_info": info })
    }

    #[test]
    fn the_allowed_status_on_a_fully_successful_capture_is_not_a_park() {
        let observed = only_event(T01);
        assert_eq!(
            classify(Some(&observed), at(0)),
            QuotaVerdict::Allowed,
            "fixture 01 is a completely successful run that nevertheless carries a \
             rate_limit_event. A rule keyed on the event's PRESENCE would park \
             this run — and every other healthy one — which is the single mistake \
             this classifier exists to not make"
        );
    }

    #[test]
    fn the_allowed_warning_status_is_not_a_park_at_any_utilization_including_one() {
        let observed = only_event(T08);
        assert_eq!(
            classify(Some(&observed), at(0)),
            QuotaVerdict::Allowed,
            "fixture 08 carries allowed_warning at 25% utilization on a completed \
             run. A warning is informational: the request was served"
        );

        let saturated = event(json!({
            "status": "allowed_warning",
            "rateLimitType": "seven_day",
            "resetsAt": 1785859200,
            "utilization": 1.0,
        }));
        assert_eq!(
            classify(Some(&saturated), at(0)),
            QuotaVerdict::Allowed,
            "a utilization of one on an ALLOWED_WARNING is still a request that \
             was served. Parking here would invent a refusal the transport never \
             reported, and utilization is not the field that says whether it did"
        );
    }

    #[test]
    fn a_rejected_status_parks_at_every_utilization_value() {
        for utilization in [json!(null), json!(0.0), json!(0.5), json!(1.0)] {
            let observed = event(json!({
                "status": "rejected",
                "rateLimitType": "five_hour",
                "utilization": utilization,
            }));
            assert!(
                matches!(
                    classify(Some(&observed), at(0)),
                    QuotaVerdict::Rejected { .. }
                ),
                "a rejected status is the transport saying the request was \
                 REFUSED. Gating that on a utilization threshold would let a \
                 refused run continue on the strength of a number that did not \
                 refuse it; utilization was {utilization}"
            );
        }
    }

    #[test]
    fn the_overage_status_field_is_not_mistaken_for_the_status_field() {
        // Fixture 01 carries `overageStatus: "rejected"` beside `status: "allowed"`: searching the
        // object for the word would park a healthy run.
        let observed = only_event(T01);
        assert_eq!(
            observed[RATE_LIMIT_INFO_FIELD]["overageStatus"],
            json!(STATUS_REJECTED),
            "the fixture must still carry the decoy, or this test proves nothing"
        );
        assert_eq!(classify(Some(&observed), at(0)), QuotaVerdict::Allowed);
    }

    #[test]
    fn the_five_hour_value_maps_to_the_five_hour_window() {
        let observed = event(json!({ "rateLimitType": WINDOW_FIVE_HOUR }));
        assert_eq!(window(Some(&observed)), QuotaWindow::FiveHour);
        assert_eq!(
            window(Some(&only_event(T01))),
            QuotaWindow::FiveHour,
            "and the committed capture agrees, so the mapping is proven against \
             the wire rather than against the test's own literal"
        );
    }

    #[test]
    fn every_seven_day_family_value_maps_to_the_seven_day_window() {
        for value in [
            WINDOW_SEVEN_DAY,
            WINDOW_SEVEN_DAY_OPUS,
            WINDOW_SEVEN_DAY_SONNET,
            WINDOW_SEVEN_DAY_OVERAGE_INCLUDED,
        ] {
            let observed = event(json!({ "rateLimitType": value }));
            assert_eq!(
                window(Some(&observed)),
                QuotaWindow::SevenDay,
                "`{value}` is a seven-day budget. What a human deciding when to \
                 resume needs is how long the wait is, and all four members \
                 answer that identically"
            );
        }
        assert_eq!(window(Some(&only_event(T08))), QuotaWindow::SevenDay);
    }

    #[test]
    fn an_unrecognised_window_value_is_carried_verbatim_rather_than_mapped() {
        let observed = event(json!({ "rateLimitType": "thirty_day_opus_max" }));
        assert_eq!(
            window(Some(&observed)),
            QuotaWindow::Unknown(Some("thirty_day_opus_max".to_string())),
            "this CLI shipped three new rateLimitType values on one version line. \
             A value outside the known set must be carried as ITSELF — mapping it \
             onto five_hour or seven_day would report a wait length nobody \
             observed, and dropping it would leave a support report with nothing \
             to grep"
        );
    }

    #[test]
    fn an_absent_a_non_object_and_a_typeless_payload_are_all_unknown_and_none_panic() {
        assert_eq!(window(None), QuotaWindow::Unknown(None), "absent");
        assert_eq!(
            window(Some(&json!({ "rate_limit_info": "not an object" }))),
            QuotaWindow::Unknown(None),
            "a non-object payload"
        );
        assert_eq!(
            window(Some(&json!({ "rate_limit_info": null }))),
            QuotaWindow::Unknown(None),
            "a null payload"
        );
        assert_eq!(
            window(Some(&json!({ "uuid": "no payload at all" }))),
            QuotaWindow::Unknown(None),
            "an event with no rate_limit_info field"
        );
        assert_eq!(
            window(Some(&event(json!({ "status": "rejected" })))),
            QuotaWindow::Unknown(None),
            "a payload with a status but no window type"
        );
        assert_eq!(
            window(Some(&event(json!({ "rateLimitType": 5 })))),
            QuotaWindow::Unknown(None),
            "a window type that is not a string is not a window type"
        );
    }

    #[test]
    fn a_rejected_payload_with_no_usable_window_still_parks_and_says_unknown() {
        let observed = event(json!({ "status": "rejected" }));
        assert_eq!(
            classify(Some(&observed), at(0)),
            QuotaVerdict::Rejected {
                window: QuotaWindow::Unknown(None),
                resets_at: None,
            },
            "a refusal whose window could not be read is still a refusal. \
             Continuing because the window was unreadable would spend a shared \
             quota on the strength of a parse failure"
        );
    }

    #[test]
    fn a_reset_time_is_read_as_an_integer_and_never_as_a_float_or_a_string() {
        let now = at(1_785_327_000);

        for shape in [
            json!(1_785_327_060.0_f64),
            json!("1785327060"),
            json!(null),
            json!({ "secs": 1_785_327_060 }),
        ] {
            let observed = event(json!({ "resetsAt": shape }));
            assert_eq!(
                reset_time(Some(&observed), now),
                None,
                "a reset time that is not an integer must yield NO reset time \
                 rather than a rounded, truncated or parsed one. A wrong instant \
                 rendered as fact is worse than an absent one, because a reader \
                 acts on it; shape was {shape}"
            );
        }

        let absent = event(json!({ "status": "rejected" }));
        assert_eq!(reset_time(Some(&absent), now), None, "an absent field");
        assert_eq!(reset_time(None, now), None, "an absent event");
    }

    #[test]
    fn a_reset_value_the_timestamp_constructor_rejects_yields_no_reset_time() {
        let now = at(1_785_327_000);
        for secs in [i64::MAX, i64::MIN, 900_000_000_000_000_i64] {
            assert!(
                DateTime::from_timestamp(secs, 0).is_none(),
                "the arm is only meaningful while the constructor really refuses \
                 {secs} — a control on the test's own premise"
            );
            let observed = event(json!({ "resetsAt": secs }));
            assert_eq!(
                reset_time(Some(&observed), now),
                None,
                "a value the timestamp constructor refuses must produce unknown, \
                 never a panic and never a wrapped date"
            );
        }
    }

    #[test]
    fn the_sanity_bound_is_asymmetric_a_full_window_ahead_and_clock_skew_only_behind() {
        let now = at(1_785_327_000);

        for (offset, expected) in [
            (RESET_SANITY_WINDOW_SECS - 1, true),
            (RESET_SANITY_WINDOW_SECS, true),
            (RESET_SANITY_WINDOW_SECS + 1, false),
        ] {
            let secs = now.timestamp() + offset;
            assert_eq!(
                reset_time(Some(&event(json!({ "resetsAt": secs }))), now).is_some(),
                expected,
                "ahead by {offset}s: the bound itself is inside, and one second \
                 past it is unknown. If resetsAt were milliseconds rather than \
                 seconds the same field would render a reset fifty-six thousand \
                 years out — as FACT, to a human deciding when to come back"
            );
        }

        // Behind: clock skew only; a reset further past is corrupted or stale.
        for (offset, expected) in [
            (RESET_MAX_SKEW_BEHIND_SECS - 1, true),
            (RESET_MAX_SKEW_BEHIND_SECS, true),
            (RESET_MAX_SKEW_BEHIND_SECS + 1, false),
            (RESET_SANITY_WINDOW_SECS - 1, false),
        ] {
            let secs = now.timestamp() - offset;
            assert_eq!(
                reset_time(Some(&event(json!({ "resetsAt": secs }))), now).is_some(),
                expected,
                "behind by {offset}s: five minutes is a clock-skew allowance, not \
                 a window. A reset that has JUST passed is a true statement about \
                 a window reopening; anything further behind is not a reset time \
                 at all, and reporting one is the misinformation CTRL-07's \
                 transparency requirement forbids"
            );
        }

        // The same offset accepted ahead and refused behind proves the asymmetry through
        // `reset_time`, not by comparing constants.
    }

    #[test]
    fn an_accepted_reset_time_round_trips_to_the_instant_its_epoch_seconds_denote() {
        // The capture's own value with a `now` one hour before it, so the test does not expire.
        const CAPTURED: i64 = 1_785_327_000;
        let now = at(CAPTURED - 3_600);

        let resets_at = reset_time(Some(&only_event(T01)), now)
            .expect("the capture's reset time is an integer inside the bound");
        assert_eq!(
            resets_at.timestamp(),
            CAPTURED,
            "the parsed instant must denote exactly the epoch SECOND on the wire. \
             A millisecond reading would land the same value in the year 58 500 \
             and a nanosecond reading would refuse to construct at all"
        );
        assert_eq!(
            resets_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            "2026-07-29T12:10:00Z",
            "and it renders as the instant a reader would check a clock against"
        );
    }

    #[test]
    fn the_park_detail_names_the_window_and_the_reset_and_never_a_dollar_figure() {
        let detail = park_detail(&QuotaWindow::FiveHour, Some(at(1_785_327_000)));
        assert!(
            detail.contains(WINDOW_FIVE_HOUR),
            "the park must name which window blocked the run: {detail}"
        );
        assert!(
            detail.contains("2026-07-29T12:10:00Z"),
            "and when it resets: {detail}"
        );

        let unknown = park_detail(&QuotaWindow::Unknown(None), None);
        assert!(
            unknown.contains(UNKNOWN),
            "an unknown window and an unknown reset are SAID rather than omitted: \
             an omission is indistinguishable from a build that never recorded \
             the field, which is the ambiguity the word closes. Got: {unknown}"
        );

        for rendered in [detail, unknown] {
            for forbidden in ["$", "usd", "USD", "cost"] {
                assert!(
                    !rendered.contains(forbidden),
                    "no dollar figure may be presented as what this run cost \
                     (D-16). Under subscription auth the CLI's total_cost_usd is \
                     a notional API-equivalent price and not a charge, and \
                     Phase 15's OQ3 spike confirmed --max-budget-usd is a \
                     post-turn breaker only. Found `{forbidden}` in: {rendered}"
                );
            }
        }
    }

    #[test]
    fn an_observed_window_string_reaching_the_journal_is_bounded_and_line_safe() {
        let hostile = format!("{}\nparked\r{}", "a".repeat(4096), "b".repeat(4096));
        let rendered = QuotaWindow::Unknown(Some(hostile)).detail();

        assert!(
            !rendered.contains('\n') && !rendered.contains('\r'),
            "the journal is one NDJSON record per line and lands in a directory \
             users commit. A window string carrying a newline is a record that \
             reads as two: {rendered}"
        );
        assert!(
            rendered.chars().count() <= MAX_OBSERVED_WINDOW_CHARS + UNKNOWN.len() + 5,
            "and it is bounded, so an oversize wire value cannot be written \
             through a record every reader reads whole: {} chars",
            rendered.chars().count()
        );
        assert!(
            rendered.starts_with(UNKNOWN),
            "it still says the window was not recognised: {rendered}"
        );
    }

    #[test]
    fn a_terminal_reason_naming_a_rate_limit_is_the_second_detector() {
        for reason in [
            "api_error_rate_limit",
            "rate_limit_exceeded",
            "rate_limited_by_rate_limit",
        ] {
            assert!(
                terminal_reason_names_a_rate_limit(Some(reason)),
                "no capture of a rejected rate_limit_event can be produced without \
                 burning quota, so the failure envelope's own terminal reason is \
                 the backstop: `{reason}`"
            );
        }
    }

    #[test]
    fn an_ordinary_api_error_is_not_reported_as_a_quota_exhaustion() {
        for reason in [
            "api_error",
            "api_error_overloaded",
            "budget_exhausted",
            "completed",
            "aborted_tools",
            "aborted_streaming",
            "error_during_execution",
        ] {
            assert!(
                !terminal_reason_names_a_rate_limit(Some(reason)),
                "the research document suggested `starts_with(\"api_error\")`; \
                 that would report `{reason}` as a quota exhaustion, naming the \
                 wrong cause and telling the user to wait for a reset that would \
                 not have fixed anything. `budget_exhausted` in particular is the \
                 post-turn --max-budget-usd breaker, which is a different \
                 constraint from the subscription quota entirely (D-16)"
            );
        }
        assert!(
            !terminal_reason_names_a_rate_limit(None),
            "a run with no terminal reason has not reported a rate limit"
        );
    }

    #[test]
    fn the_synthesised_fixtures_quota_event_classifies_as_a_rejection() {
        let payload = T09
            .lines()
            .filter(|line| is_rate_limit_line(line))
            .map(|line| serde_json::from_str::<Value>(line).expect("the quota line parses"))
            .next()
            .expect("the fixture carries a rate_limit_event");

        // A `now` one hour before the fixture's reset value, so the test does not expire.
        let resets_at = payload[RATE_LIMIT_INFO_FIELD][RESETS_AT_FIELD]
            .as_i64()
            .expect("the fixture's resetsAt is an integer");
        let now = chrono::DateTime::from_timestamp(resets_at - 3_600, 0).expect("representable");

        match classify(Some(&payload), now) {
            QuotaVerdict::Rejected {
                window,
                resets_at: at,
            } => {
                assert_eq!(
                    window,
                    QuotaWindow::SevenDay,
                    "the fixture names a seven_day window, and the whole value of a \
                     synthesised file is that its enum values are the wire's rather \
                     than plausible ones"
                );
                assert_eq!(
                    at.map(|at| at.timestamp()),
                    Some(resets_at),
                    "and its reset time is inside the sanity bound and round-trips to \
                     the epoch second on the wire"
                );
            }
            other => panic!(
                "the one status no capture exists for must classify as a rejection, \
                 or nothing in this tree exercises the park at all: {other:?}"
            ),
        }
    }

    const TRANSCRIPT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/transcripts");
    const REJECTED_FIXTURE_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/transcripts/09-rate-limit-rejected.ndjson"
    );
    const TRANSCRIPT_README: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/transcripts/README.md"
    );

    #[test]
    fn every_line_of_the_synthesised_fixture_is_a_json_object_with_a_type() {
        let lines: Vec<&str> = T09.lines().collect();
        assert!(
            lines.len() >= 4,
            "the fixture must carry the whole envelope sequence a real capture does \
             — init, the quota event, the replay and the terminal result — or it \
             proves nothing about how the driver reads one. Got {} lines",
            lines.len()
        );

        for (index, line) in lines.iter().enumerate() {
            let value: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("line {} of the fixture is not JSON: {e}", index + 1));
            assert!(
                value.get("type").is_some_and(Value::is_string),
                "line {} of the fixture is no message of the wire it claims to match: {value}",
                index + 1
            );
        }
    }

    #[test]
    fn the_synthesised_fixture_matches_the_stated_ndjson_format() {
        let raw = std::fs::read_to_string(REJECTED_FIXTURE_PATH).expect("the fixture is readable");

        assert!(
            raw.ends_with('\n') && !raw.ends_with("\n\n"),
            "the directory's README states the format: one JSON object per line, ONE \
             trailing newline, no blank lines. A missing newline makes the last line \
             invisible to a line-oriented reader and a second one makes an empty \
             line the parser is then asked to explain"
        );
        for (index, line) in raw.lines().enumerate() {
            assert!(
                !line.trim().is_empty(),
                "line {} is blank, and the stated format has none",
                index + 1
            );
        }
    }

    #[test]
    fn the_transcript_readme_labels_the_synthesised_file_and_its_inventory_agrees_with_disk() {
        let readme = std::fs::read_to_string(TRANSCRIPT_README).expect("the README is readable");

        assert!(
            !readme.contains("Every `.ndjson` file in this directory is a **real capture**"),
            "the opening contract used to assert that every file here is a capture. \
             That became FALSE the moment a synthesised one landed, and a contract \
             left to be discovered by a reader is the quiet lie this directory's own \
             redaction record exists to prevent"
        );
        assert!(
            readme.contains("09-rate-limit-rejected.ndjson"),
            "the README must name the synthesised file"
        );
        assert!(
            readme.contains("synthesised") || readme.contains("SYNTHESISED"),
            "and must say plainly that it is synthesised, so no later reader mistakes \
             it for a capture"
        );

        // Both directions: no fixture the README omits, and no README entry without a file.
        let mut on_disk: Vec<String> = std::fs::read_dir(TRANSCRIPT_DIR)
            .expect("the transcript directory is readable")
            .map(|entry| entry.expect("a readable dir entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".ndjson"))
            .collect();
        on_disk.sort();

        let mut described: Vec<String> = readme
            .lines()
            .filter(|line| line.starts_with("| `"))
            .filter_map(|line| line.split('`').nth(1).map(str::to_string))
            .filter(|name| name.ends_with(".ndjson"))
            .collect();
        described.sort();

        assert_eq!(
            described, on_disk,
            "the README's per-file table and the directory's contents must agree. A \
             fixture nobody described is one a later reader cannot tell a capture \
             from a construction, and a described file that is gone is a claim about \
             evidence that is not there"
        );
    }
}
