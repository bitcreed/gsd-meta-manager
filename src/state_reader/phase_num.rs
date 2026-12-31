//! A GSD phase number: `07.1`, `7.1` and `7.01` are one value, and `M-NN` (`3-01`) sorts after its
//! milestone's decimals. A letter id (`M-2`, `4a`) does not parse: callers abstain, never read 0.

use std::fmt;

use super::phase_identity::depad;

/// What a scanner counts as an id, never identity. Only the exact strings `milestone-prefixed` and
/// `bracket` opt in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PhaseIdConvention {
    /// Integer ids with decimals (`3`, `07.1`), letter-prefixed project codes.
    #[default]
    Legacy,
    /// gsd-core's `M-NN` ids (`3-01`, directory `03-01-alpha`).
    MilestonePrefixed,
    /// gsd-core's bracket ids (`### [GSD.02] 05:`, directory `GSD.02-05-real-work`), identified by
    /// the qualified key, not [`PhaseNum`].
    Bracket,
}

impl PhaseIdConvention {
    pub fn from_config_value(value: Option<&str>) -> Self {
        match value {
            Some("milestone-prefixed") => Self::MilestonePrefixed,
            Some("bracket") => Self::Bracket,
            _ => Self::Legacy,
        }
    }
}

/// Field order is the sort order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PhaseNum {
    major: u32,
    sub: Option<u32>,
    decimals: Vec<u32>,
}

fn digits(seg: &str) -> Option<u32> {
    if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    seg.parse::<u32>().ok()
}

impl PhaseNum {
    /// Accepts `7`, `07.1`, `03-01`, `3-01.1`; `None` for anything else, `3-01-02` and `3.1-01`
    /// included.
    pub fn parse(text: &str) -> Option<PhaseNum> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let mut segs = text.split('.');
        let first = segs.next()?;
        let (major, sub) = match first.split_once('-') {
            Some((m, s)) => (digits(m)?, Some(digits(s)?)),
            None => (digits(first)?, None),
        };
        let mut decimals = Vec::new();
        for seg in segs {
            decimals.push(digits(seg)?);
        }
        Some(PhaseNum {
            major,
            sub,
            decimals,
        })
    }

    /// The leading integer: `7` for `7.1`, `999` for `999.2`, and the
    /// milestone (`3`) for `3-01`.
    pub fn major(&self) -> u32 {
        self.major
    }

    pub fn has_milestone_segment(&self) -> bool {
        self.sub.is_some()
    }

    /// GSD's directory/file-prefix spelling: the integer part (and the `M-NN`
    /// segment) zero-padded to two digits, any decimal tail as written
    /// canonically — `7.1` → `07.1`, `5` → `05`, `3-1` → `03-01`.
    pub fn padded(&self) -> String {
        let mut out = format!("{:02}", self.major);
        if let Some(sub) = self.sub {
            out.push_str(&format!("-{sub:02}"));
        }
        for seg in &self.decimals {
            out.push('.');
            out.push_str(&seg.to_string());
        }
        out
    }
}

impl From<u32> for PhaseNum {
    fn from(n: u32) -> Self {
        PhaseNum {
            major: n,
            sub: None,
            decimals: Vec::new(),
        }
    }
}

/// `PhaseNum::from(4) == 4`, and `7.1 != 7`, `3-01 != 3` — an integer only
/// equals a bare single-segment phase number.
impl PartialEq<u32> for PhaseNum {
    fn eq(&self, other: &u32) -> bool {
        self.sub.is_none() && self.decimals.is_empty() && self.major == *other
    }
}

/// The canonical, unpadded spelling: `07.1` displays as `7.1`, and `03-1` as
/// `3-01` (the ROADMAP spelling).
impl fmt::Display for PhaseNum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.major)?;
        if let Some(sub) = self.sub {
            write!(f, "-{sub:02}")?;
        }
        for seg in &self.decimals {
            write!(f, ".{seg}")?;
        }
        Ok(())
    }
}

/// Leading zeros dropped and the letter upper-cased; decimals stay as written, as gsd-core does not
/// match `04A.01` to `4A.1`.
pub(crate) fn letter_phase_key(id: &str) -> Option<String> {
    let id = id.trim();
    let digits_end = id.bytes().take_while(u8::is_ascii_digit).count();
    let letter = *id.as_bytes().get(digits_end)?;
    if digits_end == 0 || !letter.is_ascii_alphabetic() {
        return None;
    }
    let decimals = &id[digits_end + 1..];
    let well_formed = decimals.is_empty()
        || decimals.strip_prefix('.').is_some_and(|tail| {
            tail.split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        });
    well_formed.then(|| {
        format!(
            "{}{}{decimals}",
            depad(&id[..digits_end]),
            char::from(letter.to_ascii_uppercase())
        )
    })
}

/// Numeric (`07.1` -> `7.1`), letter (`04a` -> `4A`), else the trimmed text; the key of a key is
/// itself.
pub fn phase_key(id: &str) -> String {
    match PhaseNum::parse(id) {
        Some(n) => n.to_string(),
        None => letter_phase_key(id).unwrap_or_else(|| id.trim().to_string()),
    }
}

/// Whether two written phase ids name the same phase (`7.1` and `07.1` do).
pub fn same_phase(a: &str, b: &str) -> bool {
    phase_key(a) == phase_key(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_is_not_identity() {
        assert_eq!(PhaseNum::parse("07.1"), PhaseNum::parse("7.1"));
        assert_eq!(PhaseNum::parse("05"), PhaseNum::parse("5"));
        assert_eq!(PhaseNum::parse("05").unwrap(), 5);
        assert!(same_phase("07.1", "7.1"));
        assert!(!same_phase("7.1", "7"));
        assert_eq!(phase_key("07.1"), "7.1");
    }

    #[test]
    fn decimal_phases_order_between_their_neighbours() {
        let p = |s| PhaseNum::parse(s).unwrap();
        assert!(p("7") < p("7.1"));
        assert!(p("7.1") < p("7.2"));
        assert!(p("7.2") < p("8"));
        assert!(p("9") < p("10"), "numeric, not lexical");
        assert!(p("7.9") < p("7.10"), "segment-wise, not decimal-fraction");
    }

    #[test]
    fn inserted_three_segment_phases_order_between_their_neighbours() {
        // gsd-core #5583: insert after 15.2 nests to 15.2.1, --sibling gives 15.3.
        let p = |s| PhaseNum::parse(s).unwrap();
        assert!(p("15") < p("15.2"));
        assert!(p("15.2") < p("15.2.1"));
        assert!(p("15.2.1") < p("15.3"));
        assert!(p("15.3") < p("16"));
        assert_eq!(PhaseNum::parse("15.2.1"), PhaseNum::parse("15.02.01"));
        assert!(same_phase("15.2.1", "15.02.1"));
        assert!(!same_phase("15.2.1", "15.2"));
        assert_eq!(phase_key("15.02.01"), "15.2.1");
    }

    #[test]
    fn non_numeric_ids_abstain() {
        for bad in [
            "",
            "M-2",
            "AB-29",
            "4a",
            "7.",
            ".1",
            "7..1",
            "-1",
            "phase 3",
            "3-",
            "-01",
            "3--01",
            "3-01-02",
            "3.1-01",
            "3-01a",
            "3-99999999999",
        ] {
            assert_eq!(PhaseNum::parse(bad), None, "{bad:?}");
        }
        assert_eq!(phase_key("M-2"), "M-2");
    }

    #[test]
    fn a_letter_id_has_one_key() {
        for (spellings, key) in [
            (&["4A", "04A", "04a", "4a", " 4A "][..], "4A"),
            (&["12a", "12A"], "12A"),
            (&["04A.1", "4A.1", "4a.1"], "4A.1"),
            (&["00b"], "0B"),
        ] {
            for id in spellings {
                assert_eq!(phase_key(id), key, "{id:?}");
                assert_eq!(phase_key(key), key, "the key of a key");
            }
        }
        let ids = ["4A", "4", "4B", "4A.1", "4A.01"];
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert!(!same_phase(a, b), "{a} and {b}");
            }
        }
        for text in [
            "4AB", "A4", "4A.", "4A-1", "3-01a", "M-2", "4A..1", "4é", "",
        ] {
            assert_eq!(phase_key(text), text);
            assert_eq!(letter_phase_key(text), None, "{text:?}");
        }
    }

    #[test]
    fn integer_equality_is_single_segment_only() {
        assert!(PhaseNum::parse("7.1").unwrap() != 7);
        assert_eq!(PhaseNum::from(7).to_string(), "7");
        assert_eq!(PhaseNum::parse("07.01").unwrap().to_string(), "7.1");
    }

    #[test]
    fn padded_is_the_directory_prefix_spelling() {
        let p = |s| PhaseNum::parse(s).unwrap();
        assert_eq!(p("7.1").padded(), "07.1");
        assert_eq!(p("5").padded(), "05");
        assert_eq!(p("13").padded(), "13");
        assert_eq!(p("999.2").major(), 999);
    }

    #[test]
    fn milestone_prefixed_ids_parse_as_one_phase_apart_from_decimals() {
        let p = |s| PhaseNum::parse(s).unwrap();
        assert_eq!(p("3-01"), p("03-01"));
        assert_eq!(p("3-01"), p("3-1"));
        assert_ne!(p("3-01"), p("3"));
        assert_ne!(p("3-01"), p("3.1"));
        assert_eq!(p("3-1").to_string(), "3-01");
        assert_eq!(p("3-01").padded(), "03-01");
        assert_eq!(p("3-01").major(), 3);
        assert!(p("3-01") != 3);
        assert_eq!(p("3-01.1").padded(), "03-01.1");
        assert_eq!(phase_key("03-01"), "3-01");
        assert!(same_phase("3-1", "03-01"));
    }

    #[test]
    fn milestone_prefixed_ids_order_after_their_milestone_and_its_decimals() {
        let p = |s| PhaseNum::parse(s).unwrap();
        assert!(p("3") < p("3.1"));
        assert!(p("3.1") < p("3-01"));
        assert!(p("3-01") < p("3-01.1"));
        assert!(p("3-01.1") < p("3-02"));
        assert!(p("3-02") < p("4"));
        assert!(p("3-09") < p("3-10"));
    }

    #[test]
    fn milestone_prefixed_convention_is_read_from_the_exact_config_value() {
        assert_eq!(
            PhaseIdConvention::from_config_value(Some("milestone-prefixed")),
            PhaseIdConvention::MilestonePrefixed
        );
        assert_eq!(
            PhaseIdConvention::from_config_value(Some("bracket")),
            PhaseIdConvention::Bracket
        );
        for other in [
            None,
            Some(""),
            Some("sequential"),
            Some("Bracket"),
            Some("BRACKET"),
            Some("Milestone-Prefixed"),
        ] {
            assert_eq!(
                PhaseIdConvention::from_config_value(other),
                PhaseIdConvention::Legacy,
                "{other:?}"
            );
        }
        assert_eq!(PhaseIdConvention::default(), PhaseIdConvention::Legacy);
    }
}
