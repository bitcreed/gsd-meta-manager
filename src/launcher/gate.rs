//! The pure dispatch and gap-round gate.
//! Nothing here counts: it reads only the store's [`RunState`], never what the driver reports.

use std::sync::{Arc, Mutex, PoisonError};

use regex::Regex;

use crate::driver::direction::control_hold;
use crate::driverctl::protocol::HookPayload;
use crate::driverctl::store::{CapLimits, Gate, GateDecision, RunState};

/// `driverctl_cli::HOOK_PROMPT_CHARS`, applied again so the rule holds whoever built the payload.
const PROMPT_CHARS: usize = 4000;

/// Whether `prompt` names phase `phase` (`phase 1`, `phase-01`, `1 --gaps`; case-insensitive). The
/// key is literal: `26.1` is not `26` or `26.10`.
pub fn mentions_phase(prompt: &str, phase: &str) -> bool {
    if prompt.is_empty() || phase.is_empty() {
        return false;
    }
    let prompt: String = prompt.chars().take(PROMPT_CHARS).collect();
    let ph = regex::escape(phase);
    // A following `.<digit>` makes a decimal phase, and `--gaps` must not start inside a longer
    // number. No lookaround in the regex crate, so a neighbour is consumed.
    let end = r"(?:$|[^0-9A-Za-z_.]|\.(?:$|[^0-9]))";
    let pattern = format!(
        r"(?i)(?:phase[\s_-]*0*{ph}{end}|-phase\s+0*{ph}{end}|(?:^|[^0-9A-Za-z_.])0*{ph}\s+--gaps)"
    );
    Regex::new(&pattern).is_ok_and(|re| re.is_match(&prompt))
}

/// Order: tripped cap, `control` (`DIRECTION.md`'s current word), gap-round rule, dispatch cap.
/// Pure.
pub fn decide_dispatch(
    payload: &HookPayload,
    state: &RunState,
    limits: &CapLimits,
    tripped: Option<&str>,
    control: Option<&str>,
) -> GateDecision {
    if let Some(cap) = tripped {
        return GateDecision::Deny(format!("run stopped by launcher cap {cap}"));
    }
    if let Some(word) = control.and_then(control_hold) {
        return GateDecision::Deny(format!(
            "control={word}; dispatch nothing new; record the in-flight worker's report, \
             then driverctl log end --reason {word}"
        ));
    }
    let prompt = payload.prompt.as_deref().unwrap_or("");
    if let Some(gl) = limits.gap_rounds {
        // BTreeMap: the first over-cap key in sorted order is named, deterministically.
        for (phase, &count) in &state.caps.gap_rounds.per_phase {
            if count > gl && mentions_phase(prompt, phase) {
                return GateDecision::Deny(format!(
                    "phase {phase} has failed verification {count} times (gap-round cap {gl}); \
                     no further dispatch for phase {phase}. Park the item with --rule gap-rounds."
                ));
            }
        }
    }
    if let Some(lim) = limits.dispatches {
        if state.hook_dispatches >= lim {
            return GateDecision::Deny(format!(
                "dispatch cap reached ({}/{lim}). Park the item with --rule launcher-cap \
                 and end the run.",
                state.hook_dispatches
            ));
        }
    }
    GateDecision::Allow
}

/// Shared with the monitor, which sets it first, then records the trip and kills the scope.
pub type Tripped = Arc<Mutex<Option<String>>>;

pub fn new_tripped() -> Tripped {
    Arc::new(Mutex::new(None))
}

pub fn tripped_cap(tripped: &Tripped) -> Option<String> {
    tripped
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// A cap trips at most once per run: `false` if one already had.
pub fn trip(tripped: &Tripped, cap: &str) -> bool {
    let mut slot = tripped.lock().unwrap_or_else(PoisonError::into_inner);
    if slot.is_some() {
        return false;
    }
    *slot = Some(cap.to_owned());
    true
}

pub struct CapGate {
    limits: CapLimits,
    tripped: Tripped,
}

impl CapGate {
    pub fn new(limits: CapLimits, tripped: Tripped) -> Self {
        CapGate { limits, tripped }
    }

    /// The `tripped` lock is taken briefly inside the store's mutex; the monitor never holds it
    /// while asking for the store, so no deadlock.
    pub fn into_gate(self) -> Gate {
        let CapGate { limits, tripped } = self;
        Box::new(move |payload, state, control| {
            let cap = tripped_cap(&tripped);
            decide_dispatch(payload, state, &limits, cap.as_deref(), control)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dispatch(prompt: &str) -> HookPayload {
        HookPayload {
            hook_event_name: Some("PreToolUse".to_owned()),
            tool_name: Some("Agent".to_owned()),
            prompt: Some(prompt.to_owned()),
            ..HookPayload::default()
        }
    }

    fn state(hook_dispatches: u32, per_phase: &[(&str, u32)]) -> RunState {
        let mut state = RunState {
            hook_dispatches,
            ..RunState::default()
        };
        for (phase, count) in per_phase {
            state
                .caps
                .gap_rounds
                .per_phase
                .insert((*phase).to_owned(), *count);
        }
        state
    }

    fn limits(dispatches: Option<u32>, gap_rounds: Option<u32>) -> CapLimits {
        CapLimits {
            dispatches,
            wall_clock_min: None,
            gap_rounds,
        }
    }

    fn denied(decision: &GateDecision) -> &str {
        match decision {
            GateDecision::Deny(reason) => reason,
            GateDecision::Allow => panic!("expected a denial"),
        }
    }

    #[test]
    fn the_phase_forms_the_spike_accepts_all_name_phase_1() {
        for prompt in [
            "run phase 1 now",
            "run phase 01 now",
            "run phase-1 now",
            "run phase_1 now",
            "go -phase 1",
            "/gsd-plan-phase 1 --gaps",
            "1 --gaps",
            "01 --gaps",
            "PHASE 1",
            "Phase\t1",
        ] {
            assert!(mentions_phase(prompt, "1"), "{prompt:?}");
        }
    }

    #[test]
    fn phase_10_is_not_phase_1_and_other_prompts_do_not_match() {
        for prompt in [
            "run phase 10",
            "run phase 11 --gaps",
            "11 --gaps",
            "phase 2",
            "no phase here",
        ] {
            assert!(!mentions_phase(prompt, "1"), "{prompt:?}");
        }
    }

    #[test]
    fn a_decimal_phase_key_is_matched_literally() {
        assert!(mentions_phase("verify phase 26.1 again", "26.1"));
        assert!(!mentions_phase("verify phase 26x1 again", "26.1"));
        assert!(!mentions_phase("verify phase 26 again", "26.1"));
    }

    #[test]
    fn a_letter_or_nested_decimal_key_names_its_own_dispatch() {
        for (prompt, key, parent) in [
            ("/gsd-plan-phase 7.1.2 --gaps", "7.1.2", "7.1"),
            ("/gsd-plan-phase 12A --gaps", "12A", "12"),
        ] {
            assert!(mentions_phase(prompt, key), "{prompt:?}");
            assert!(!mentions_phase(prompt, parent), "{prompt:?}");
        }
    }

    #[test]
    fn a_decimal_phase_is_not_its_integer_parent_and_the_reverse() {
        let key = |prompt: &str, phase: &str| mentions_phase(prompt, phase);
        for prompt in [
            "verify phase 26.1 again",
            "/gsd-plan-phase 26.1 --gaps",
            "26.1 --gaps",
            "phase 26.10",
            "phase 260",
            "phase-26.1",
        ] {
            assert!(!key(prompt, "26"), "26 must not match {prompt:?}");
        }
        assert!(!key("26.1 --gaps", "1"), "1 is not the tail of 26.1");
        assert!(!key("phase 26.1", "1"));
        assert!(!key("/gsd-plan-phase 260 --gaps", "26"));
        assert!(!key("phase 26.10", "26.1"), "26.1 is not 26.10");
        assert!(!key("phase 26.1.2", "26.1"));
        assert!(!key("phase 260", "26.1"));

        for (prompt, phase) in [
            ("verify phase 26 again", "26"),
            ("phase 26", "26"),
            ("phase 26.", "26"),
            ("phase 26. Then stop", "26"),
            ("phase 26, then 27", "26"),
            ("phase 26\nnext", "26"),
            ("/gsd-plan-phase 26 --gaps", "26"),
            ("26 --gaps", "26"),
            ("phase 26.1", "26.1"),
            ("phase 26.10", "26.10"),
            ("/gsd-plan-phase 26.1 --gaps", "26.1"),
            ("26.1 --gaps", "26.1"),
            ("phase 26.1.", "26.1"),
            ("phase-26", "26"),
        ] {
            assert!(key(prompt, phase), "{phase} must match {prompt:?}");
        }
    }

    #[test]
    fn the_gap_rule_denies_a_decimal_phase_only_under_its_own_count() {
        let lim = limits(None, Some(2));
        // Phase 26 is over the cap; a dispatch for 26.1 is a different phase.
        assert_eq!(
            decide_dispatch(
                &dispatch("/gsd-plan-phase 26.1 --gaps"),
                &state(0, &[("26", 3)]),
                &lim,
                None,
                None
            ),
            GateDecision::Allow
        );
        let decision = decide_dispatch(
            &dispatch("/gsd-plan-phase 26.1 --gaps"),
            &state(0, &[("26", 3), ("26.1", 3)]),
            &lim,
            None,
            None,
        );
        assert!(
            denied(&decision).starts_with("phase 26.1 has failed verification 3 times"),
            "{decision:?}"
        );
    }

    #[test]
    fn matching_is_applied_to_the_first_4000_characters_only() {
        let padding = "x".repeat(PROMPT_CHARS - "phase 1".chars().count());
        assert!(mentions_phase(&format!("{padding}phase 1"), "1"));
        assert!(!mentions_phase(&format!("{padding}xphase 1"), "1"));
        // Multi-byte characters count as one: 3999 of them leave room for one more.
        let wide = "é".repeat(PROMPT_CHARS - 1);
        assert!(!mentions_phase(&format!("{wide}phase 1"), "1"));
        assert!(mentions_phase(&format!("{}phase 1", "é".repeat(100)), "1"));
    }

    #[test]
    fn an_empty_prompt_or_phase_never_matches() {
        assert!(!mentions_phase("", "1"));
        assert!(!mentions_phase("phase 1", ""));
        assert!(!mentions_phase("", ""));
    }

    #[test]
    fn an_empty_per_phase_map_allows_every_dispatch_through_the_gap_rule() {
        let decision = decide_dispatch(
            &dispatch("phase 1 --gaps"),
            &state(0, &[]),
            &limits(None, Some(0)),
            None,
            None,
        );
        assert_eq!(decision, GateDecision::Allow);
        let missing = HookPayload {
            prompt: None,
            ..dispatch("")
        };
        assert_eq!(
            decide_dispatch(
                &missing,
                &state(0, &[("1", 9)]),
                &limits(None, Some(0)),
                None,
                None
            ),
            GateDecision::Allow,
            "a payload with no prompt names no phase"
        );
    }

    #[test]
    fn the_dispatch_cap_allows_dispatch_l_and_denies_l_plus_1() {
        let lim = limits(Some(3), None);
        for used in 0..3 {
            assert_eq!(
                decide_dispatch(&dispatch("x"), &state(used, &[]), &lim, None, None),
                GateDecision::Allow,
                "dispatch {} of 3",
                used + 1
            );
        }
        let decision = decide_dispatch(&dispatch("x"), &state(3, &[]), &lim, None, None);
        assert!(
            denied(&decision).starts_with("dispatch cap reached (3/3)."),
            "{decision:?}"
        );
    }

    #[test]
    fn limit_zero_denies_the_first_dispatch() {
        let decision = decide_dispatch(
            &dispatch("x"),
            &state(0, &[]),
            &limits(Some(0), None),
            None,
            None,
        );
        assert!(denied(&decision).starts_with("dispatch cap reached (0/0)."));
    }

    #[test]
    fn the_gap_cap_allows_at_count_l_and_denies_at_l_plus_1() {
        let lim = limits(None, Some(2));
        let prompt = dispatch("/gsd-plan-phase 1 --gaps");
        assert_eq!(
            decide_dispatch(&prompt, &state(0, &[("1", 2)]), &lim, None, None),
            GateDecision::Allow
        );
        let decision = decide_dispatch(&prompt, &state(0, &[("1", 3)]), &lim, None, None);
        assert_eq!(
            denied(&decision),
            "phase 1 has failed verification 3 times (gap-round cap 2); no further dispatch \
             for phase 1. Park the item with --rule gap-rounds."
        );
        // A dispatch naming another phase is untouched.
        assert_eq!(
            decide_dispatch(
                &dispatch("phase 2"),
                &state(0, &[("1", 3)]),
                &lim,
                None,
                None
            ),
            GateDecision::Allow
        );
    }

    #[test]
    fn gap_limit_zero_denies_the_first_dispatch_naming_a_phase_at_count_1() {
        let lim = limits(None, Some(0));
        assert_eq!(
            decide_dispatch(
                &dispatch("phase 1"),
                &state(0, &[("1", 0)]),
                &lim,
                None,
                None
            ),
            GateDecision::Allow
        );
        let decision = decide_dispatch(
            &dispatch("phase 1"),
            &state(0, &[("1", 1)]),
            &lim,
            None,
            None,
        );
        assert!(denied(&decision).contains("failed verification 1 times (gap-round cap 0)"));
    }

    #[test]
    fn the_gap_rule_is_decided_before_the_dispatch_cap() {
        let decision = decide_dispatch(
            &dispatch("phase 1"),
            &state(5, &[("1", 3)]),
            &limits(Some(5), Some(2)),
            None,
            None,
        );
        assert!(denied(&decision).starts_with("phase 1 has failed verification"));
    }

    #[test]
    fn a_tripped_cap_denies_everything_first() {
        let decision = decide_dispatch(
            &dispatch("anything"),
            &state(0, &[]),
            &limits(None, None),
            Some("gap_rounds"),
            None,
        );
        assert_eq!(denied(&decision), "run stopped by launcher cap gap_rounds");
    }

    #[test]
    fn the_cap_gate_reads_the_shared_trip_and_a_cap_trips_once() {
        let tripped = new_tripped();
        let mut gate = CapGate::new(limits(Some(10), None), Tripped::clone(&tripped)).into_gate();
        let payload = dispatch("x");
        let state = state(0, &[]);
        assert_eq!(gate(&payload, &state, None), GateDecision::Allow);
        assert!(trip(&tripped, "wall_clock_min"));
        assert!(!trip(&tripped, "gap_rounds"), "the second trip is a no-op");
        assert_eq!(tripped_cap(&tripped).as_deref(), Some("wall_clock_min"));
        assert_eq!(
            gate(&payload, &state, None),
            GateDecision::Deny("run stopped by launcher cap wall_clock_min".to_owned())
        );
    }

    #[test]
    fn control_pause_and_stop_deny_a_dispatch_with_the_exact_reason() {
        for word in ["pause", "stop"] {
            let decision = decide_dispatch(
                &dispatch("anything"),
                &state(0, &[]),
                &limits(None, None),
                None,
                Some(word),
            );
            assert_eq!(
                denied(&decision),
                format!(
                    "control={word}; dispatch nothing new; record the in-flight worker's \
                     report, then driverctl log end --reason {word}"
                )
            );
        }
    }

    #[test]
    fn control_is_matched_case_insensitively_and_names_the_canonical_word() {
        for (given, word) in [
            ("Pause", "pause"),
            ("PAUSE", "pause"),
            (" Stop ", "stop"),
            ("sTOP", "stop"),
        ] {
            let decision = decide_dispatch(
                &dispatch("anything"),
                &state(0, &[]),
                &limits(None, None),
                None,
                Some(given),
            );
            assert!(
                denied(&decision).starts_with(&format!("control={word};")),
                "{given:?}: {decision:?}"
            );
        }
    }

    #[test]
    fn control_run_or_absent_falls_through_to_the_existing_rules() {
        for control in [Some("run"), Some("other"), None] {
            assert_eq!(
                decide_dispatch(
                    &dispatch("x"),
                    &state(0, &[]),
                    &limits(Some(5), None),
                    None,
                    control
                ),
                GateDecision::Allow,
                "{control:?}"
            );
            let decision = decide_dispatch(
                &dispatch("x"),
                &state(5, &[]),
                &limits(Some(5), None),
                None,
                control,
            );
            assert!(
                denied(&decision).starts_with("dispatch cap reached (5/5)."),
                "{control:?}: {decision:?}"
            );
        }
    }

    #[test]
    fn a_tripped_cap_wins_over_control_and_control_wins_over_the_cap_rules() {
        let tripped = decide_dispatch(
            &dispatch("phase 1"),
            &state(9, &[("1", 9)]),
            &limits(Some(1), Some(1)),
            Some("wall_clock_min"),
            Some("pause"),
        );
        assert_eq!(
            denied(&tripped),
            "run stopped by launcher cap wall_clock_min"
        );

        let control = decide_dispatch(
            &dispatch("phase 1"),
            &state(9, &[("1", 9)]),
            &limits(Some(1), Some(1)),
            None,
            Some("stop"),
        );
        assert!(denied(&control).starts_with("control=stop;"), "{control:?}");
    }

    #[test]
    fn the_cap_gate_hands_the_store_control_word_to_the_decision() {
        let mut gate = CapGate::new(limits(None, None), new_tripped()).into_gate();
        assert_eq!(
            gate(&dispatch("x"), &state(0, &[]), Some("run")),
            GateDecision::Allow
        );
        let decision = gate(&dispatch("x"), &state(0, &[]), Some("pause"));
        assert!(
            denied(&decision).starts_with("control=pause;"),
            "{decision:?}"
        );
    }
}
