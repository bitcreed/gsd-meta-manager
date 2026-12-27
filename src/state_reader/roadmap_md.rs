use super::owner_items::markdown::split_table_row;
use super::phase_identity::{custom_fold, is_clean_id, is_custom_shaped, ScanMode};
use super::phase_num::{phase_key, PhaseIdConvention, PhaseNum};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;
use std::sync::{LazyLock, OnceLock};

#[derive(Debug, Clone, PartialEq)]
pub struct RoadmapPhase {
    pub number: String,
    pub name: String,
    pub description: String,
    pub completed: bool,
    pub total_plans: u32,
    pub completed_plans: u32,
    /// The phase identifiers this phase's `**Depends on**:` line declares, in
    /// the order written. Empty when the entry has no dependency line. The
    /// entry's own phase is never listed (gsd-core #4764); see
    /// [`parse_depends_on`] for the grammar.
    ///
    /// **Declared, never inferred.** GSD's own router gates two of its three
    /// forward-motion actions on `deps_satisfied` (`init.cjs:2037-2064`), so a
    /// dependency condition has to read what the roadmap says. Deriving one from
    /// phase numbering — "20 depends on 19" — is exactly the kind of guess that
    /// drifts from the runtime the driver is driving, and an absent line means
    /// *no declared dependencies*, not *unknown*.
    pub depends_on: Vec<String>,
}

/// Aggregate phase/plan counts parsed from a ROADMAP.md Progress table, for the
/// current milestone when the table is grouped by milestone.
///
/// The Progress table is the authoritative source of progress counts for a GSD
/// 1.8.0 roadmap. mod.rs prefers this over STATE.md frontmatter when present;
/// when [`roadmap_progress`] returns `None` the caller keeps the STATE.md counts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoadmapProgress {
    pub total_phases: u32,
    pub completed_phases: u32,
    pub total_plans: u32,
    pub completed_plans: u32,
}

/// Phase-ID token used inside the phase recognizers.
///
/// Accepts:
/// - bare numeric / decimal IDs (`4`, `0.3`, `14`, `26`)
/// - letter-prefixed (project-code) IDs (`M-2`, `AB-29`)
/// - a trailing letter (covers backlog sentinels like `999.x`)
/// - letter-suffixed ids with dotted sub-phases (`12A`, `12A.1`, `23A.1.2`) —
///   gsd-core's canonical `PHASE_NUMBER_TOKEN_SOURCE` `\d+[A-Z]?(?:\.\d+)*`
///   (`src/phase-id.cts:65`, #2128 / #4830)
///
/// The optional leading `[A-Za-z]{1,4}-` is the project-code/milestone prefix;
/// the numeric body is `[0-9][0-9.]*` with an optional trailing `[A-Za-z]`,
/// then any number of `.N` segments. A strict superset of the upstream token:
/// for letter-free input the `.N` tail adds nothing the greedy `[0-9.]*` body
/// has not already consumed, so every decimal, padded, prefixed and sentinel
/// match is unchanged; only a letter followed by `.N` segments newly matches.
const PHASE_ID: &str = r"(?:[A-Za-z]{1,4}-)?[0-9][0-9.]*[A-Za-z]?(?:\.[0-9]+)*";

/// [`PHASE_ID`] with gsd-core's `milestone-prefixed` `M-NN` segment: one
/// optional `-NN` after the leading digit run (`3-01`, `03-01.1`). Upstream's
/// `PHASE_NUMBER_TOKEN_SOURCE_MILESTONE_PREFIXED` (`src/phase-id.cts`, v1.20.1,
/// #5675 / #5676), which the `regex` crate reads in linear time. Only used
/// when `.planning/config.json` opts in (see [`phase_id_source`]).
const PHASE_ID_MILESTONE_PREFIXED: &str =
    r"(?:[A-Za-z]{1,4}-)?[0-9]+(?:-[0-9]+)?[0-9.]*[A-Za-z]?(?:\.[0-9]+)*";

/// The id token a scanner reads under `convention` (upstream
/// `phaseNumberTokenSource`). [`PhaseIdConvention::Legacy`] is exactly
/// [`PHASE_ID`], so a project that did not opt in compiles the same pattern
/// strings it compiled before (upstream `phaseHeadingPrefixSrcFor`'s rule).
fn phase_id_source(convention: PhaseIdConvention) -> &'static str {
    match convention {
        // Bracket reads the legacy token too: a `### Phase 09:` heading still
        // reads under it (the migration window), and the bracket intro below
        // decides whether the token is a qualified bracket phase.
        PhaseIdConvention::Legacy | PhaseIdConvention::Bracket => PHASE_ID,
        PhaseIdConvention::MilestonePrefixed => PHASE_ID_MILESTONE_PREFIXED,
    }
}

/// One compiled regex per convention (Legacy, `M-NN`, bracket). `build`
/// receives the id token source.
fn per_convention(
    slots: &'static [OnceLock<Regex>; 3],
    convention: PhaseIdConvention,
    build: impl FnOnce(&'static str) -> String,
) -> &'static Regex {
    let slot = match convention {
        PhaseIdConvention::Legacy => &slots[0],
        PhaseIdConvention::MilestonePrefixed => &slots[1],
        PhaseIdConvention::Bracket => &slots[2],
    };
    slot.get_or_init(|| Regex::new(&build(phase_id_source(convention))).unwrap())
}

/// The bracket reader intro: `[CODE.MM]`, then optional blanks and an optional
/// `Phase` label, or a bare `Phase` label (the migration window). The bracket
/// interior is `{CODE}.{MM}` with the canonical milestone width
/// (`BRACKET_ID_SRC`, `src/phase-id.cts:247`, v1.24.0) and is matched
/// case-insensitively and ASCII-only, as upstream compiles `/i` without `/u`.
///
/// Port of `bracketAltIntroSrcFor` / `phaseHeadingPrefixSrcFor`
/// (`src/phase-id.cts:359-363`, `:385-404`, v1.24.0). Upstream's intro is
/// `\[ID\][ \t]*(?:Phase\s+|(?=\d))`; the `regex` crate has no lookahead, so the
/// `(?=\d)` arm becomes an optional `Phase` label directly before the id token.
/// The two are equivalent for every input a scanner accepts: the token that
/// follows is digit-led for a bracket line (a letter-led token after a bracket
/// is dropped by [`bracket_number`]). The interior is not captured; the number
/// is read back from the text before the id token ([`bracket_lead`]), so the
/// capture-group numbering of the Legacy and `M-NN` patterns is untouched.
const BRACKET_INTRO: &str = r"(?:\[[A-Za-z][A-Za-z0-9_]*\.(?:[1-9][0-9]{2,}|[0-9]{2})\][ \t]*(?:(?i-u:phase)\s+)?|(?i-u:phase)\s+)";

/// What precedes the id token of a phase line: `Phase ` for Legacy and `M-NN`
/// (so their pattern strings are exactly what they were), the bracket intro
/// under bracket.
fn phase_intro(convention: PhaseIdConvention) -> &'static str {
    match convention {
        PhaseIdConvention::Bracket => BRACKET_INTRO,
        PhaseIdConvention::Legacy | PhaseIdConvention::MilestonePrefixed => "Phase ",
    }
}

/// The `[CODE.MM]` a phase line's text before its id token ends with, as
/// `(CODE, MM)`: `- [ ] **[GSD.02] ` and `### [GSD.02] Phase ` both do. `None`
/// for a legacy `Phase ` lead.
fn bracket_lead(before_token: &str) -> Option<(String, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"\[([A-Za-z][A-Za-z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})\][ \t]*(?:(?i-u:phase)\s+)?$",
        )
        .unwrap()
    });
    let caps = re.captures(before_token)?;
    Some((caps[1].to_string(), caps[2].to_string()))
}

/// The identity a phase line's id token names. Under Legacy and `M-NN` the token
/// as written. Under bracket: a `[CODE.MM]` lead makes it the canonical
/// qualified key (`GSD.02-05`, code upper-cased), or `None` when a segment is
/// not canonical or the token is not digit-led (`[GSD.2] 5:`, `[GSD.02] 12A:`
/// are no bracket phase, D-03); a bare `Phase 09` lead keeps the numeric token
/// (the migration window).
fn bracket_number(
    convention: PhaseIdConvention,
    line: &str,
    caps: &regex::Captures<'_>,
    group: usize,
) -> Option<String> {
    let token = caps.get(group)?;
    if convention != PhaseIdConvention::Bracket {
        return Some(token.as_str().to_string());
    }
    match bracket_lead(&line[..token.start()]) {
        None => Some(token.as_str().to_string()),
        Some((code, milestone)) => super::phase_identity::qualified_key(
            &code,
            &milestone,
            token.as_str().trim_end_matches(['.', ',']),
        ),
    }
}

/// A custom-grammar phase heading (`phase_naming: "custom"`): `##`-`####`,
/// at most three leading spaces, `Phase`, a token with no blank, colon or
/// newline, an optional parenthetical tag, a colon. Groups: 1=the token,
/// 2=the title.
///
/// Port of the heading scan in `customIdentityIndex` (`src/phase-id.cts:1798-1801`,
/// v1.24.0): `^Phase[ \t]+([^ \t:\n]+)(?:[ \t]+\([^)\n]*\))?[ \t]*:` over a
/// level 2-4 heading's text, here anchored on the whole line. The colon is
/// required (a custom heading without one is no phase), `Phase` is
/// case-sensitive, and a fenced line is excluded by the callers.
fn custom_heading_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^ {0,3}#{2,4}[ \t]+Phase[ \t]+([^ \t:\n]+)(?:[ \t]+\([^)\n]*\))?[ \t]*:\s*(.*)$",
        )
        .unwrap()
    })
}

/// The id a custom heading line declares, with its title: `None` for any other
/// line, for a token [`is_clean_id`] refuses, and (as a phase) for a
/// legacy-shaped token, which only the numeric scanners read.
fn custom_heading(line: &str, include_legacy_shaped: bool) -> Option<(String, String)> {
    let caps = custom_heading_re().captures(line)?;
    let token = &caps[1];
    if !is_clean_id(token) || (!include_legacy_shaped && !is_custom_shaped(token)) {
        return None;
    }
    Some((token.to_string(), caps[2].trim().to_string()))
}

/// The ids a ROADMAP's custom-grammar headings declare, in document order,
/// de-duplicated by [`custom_fold`]: legacy-shaped ids (`2`) included, because
/// they take part in a custom project's declared ordering. Fenced code is
/// ignored. Feeds `IdentityContext::build`.
pub fn custom_heading_ids(content: &str) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    let fenced = fenced_line_mask(&lines);
    let mut ids: Vec<String> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if fenced[i] {
            continue;
        }
        let Some((id, _)) = custom_heading(line, true) else {
            continue;
        };
        let fold = custom_fold(&id);
        if !ids.iter().any(|seen| custom_fold(seen) == fold) {
            ids.push(id);
        }
    }
    ids
}

/// The checklist bullet grammar that carries a custom phase's status:
/// `- [x] **Phase AUTH: Login**`. Groups: 1=checkbox, 2=strike-open, 3=token.
///
/// Port of `parsePhaseChecklistLine` with the custom token (v1.24.0), the
/// upstream lookahead rewritten as a consumed class. Applied only to ids a
/// heading declares ([`CustomScan::checklist`]): a bullet declares nothing.
fn custom_checklist_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"{open}(~~)?(?:{bold})?Phase\s+([^ \t:\n]+)(?:\s*\([^)\n]{{0,200}}\))?[:\s]",
            open = phase_entry_open("[-*]", true),
            bold = PHASE_ENTRY_BOLD_OPEN,
        ))
        .unwrap()
    })
}

/// [`retired_id`] for a custom token. Group 1 is the token, which ends at
/// emphasis or strike marks as well.
fn custom_retired_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"{open}~~[ \t]*(?:{bold})?Phase\s+([^ \t:\n*~]+).*?~~",
            open = phase_entry_open("[-*]", false),
            bold = PHASE_ENTRY_BOLD_OPEN,
        ))
        .unwrap()
    })
}

/// The plan-row grammar of a custom phase: `- [x] AUTH-01-PLAN.md`. Groups:
/// 1=checkbox, 2=the stem before `-NN-PLAN.md`. The template form
/// ([`plan_checklist_re`]) is not read here: `- [x] AUTH-01: ...` is also how
/// GSD writes a requirement.
fn custom_plan_row_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*- \[([ xX])\] (\S+?)-\d+-PLAN\.md").unwrap())
}

/// What a custom-mode ROADMAP scan adds beside the numeric scanners: the
/// custom-shaped ids its headings declare, keyed by [`custom_fold`] to the
/// declared spelling. Built once per scan; absent outside custom naming.
struct CustomScan {
    declared: HashMap<String, String>,
}

impl CustomScan {
    fn new(lines: &[&str], fenced: &[bool]) -> Self {
        let mut declared = HashMap::new();
        for (i, line) in lines.iter().enumerate() {
            if fenced[i] {
                continue;
            }
            if let Some((id, _)) = custom_heading(line, false) {
                declared.entry(custom_fold(&id)).or_insert(id);
            }
        }
        CustomScan { declared }
    }

    /// A custom heading as a phase entry, or `None`.
    fn heading(&self, line: &str) -> Option<RecognizedLine> {
        let (number, name) = custom_heading(line, false)?;
        Some(RecognizedLine {
            phase: Some(RoadmapPhase {
                number,
                name,
                description: String::new(),
                completed: false,
                total_plans: 0,
                completed_plans: 0,
                depends_on: Vec::new(),
            }),
            tally: None,
            shape: EntryShape::Heading,
        })
    }

    /// The declared spelling of the custom id a heading line names: the first
    /// heading's spelling when two headings differ only in case.
    fn declared_id(&self, line: &str) -> Option<String> {
        let (id, _) = custom_heading(line, false)?;
        self.declared.get(&custom_fold(&id)).cloned()
    }

    /// The declared custom id a struck checklist bullet retires.
    fn retired_id(&self, line: &str) -> Option<String> {
        let caps = custom_retired_re().captures(line)?;
        self.declared.get(&custom_fold(&caps[1])).cloned()
    }

    /// A checklist bullet naming a declared custom id: its status only.
    fn checklist(&self, line: &str) -> Option<RecognizedLine> {
        let caps = custom_checklist_re().captures(line)?;
        let number = self.declared.get(&custom_fold(&caps[3]))?.clone();
        let retired = self.retired_id(line).is_some();
        Some(RecognizedLine {
            phase: (!retired).then(|| RoadmapPhase {
                number,
                name: String::new(),
                description: String::new(),
                completed: &caps[1] != " ",
                total_plans: 0,
                completed_plans: 0,
                depends_on: Vec::new(),
            }),
            tally: None,
            shape: EntryShape::Checklist,
        })
    }

    fn recognize(&self, line: &str) -> Option<RecognizedLine> {
        self.heading(line).or_else(|| self.checklist(line))
    }

    /// Whether `line` opens a custom entry (so ends the one above it).
    fn is_entry(&self, line: &str) -> bool {
        self.recognize(line).is_some()
    }

    /// Whether a plan row `- [x] AUTH-01-PLAN.md` belongs to the phase
    /// `number`: its stem must fold equal to the phase's own id. `Some(done)`
    /// when it does.
    fn plan_row(&self, line: &str, number: &str) -> Option<bool> {
        let caps = custom_plan_row_re().captures(line)?;
        (custom_fold(&caps[2]) == custom_fold(number)).then(|| &caps[1] != " ")
    }
}

/// The phase identifier a written phase reference names, in the forms this file
/// already recognises.
///
/// **One normaliser, because a gate keyed on one spelling is a gate that fails
/// open on every other** (WR-06). GSD writes a phase reference several ways —
/// `19`, `Phase 19`, `**19**`, `#19`, `19-gitsafe-git-blast-radius-envelope` —
/// and [`parse_depends_on`] already accepts the keyword form for exactly this
/// reason. A consumer comparing a table cell to an argv token by raw string
/// equality matches this repository's own spelling and silently never fires on
/// any other, which is worse than an absent gate: the journal grep that asks
/// "how often did this gate stop a run?" answers zero for a reason unrelated to
/// the gate.
///
/// Accepts an optional leading `Phase` keyword and `#`, surrounding `*`
/// emphasis, and a trailing `-<slug>`. Returns `None` when nothing identifier
/// shaped is there, so a caller can keep the raw text rather than substituting a
/// guess.
///
/// **Under [`PhaseIdConvention::MilestonePrefixed`] the id is the whole `M-NN`**
/// (`3-02`, not `3`), following upstream `parsePhaseFromProse`'s
/// `PHASE_PROSE_MILESTONE_PREFIXED_RE` and `phaseKeyFromProse`
/// (`phase-id.cts:2173-2187`, `:2225-2247`; #5626 / #5675 / #5676). The legacy
/// pattern string is unchanged.
pub fn extract_phase_id(text: &str, convention: PhaseIdConvention) -> Option<String> {
    static ID_AT_START: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let id_at_start = per_convention(&ID_AT_START, convention, |id| format!(r"^({id})"));

    let trimmed = text
        .trim()
        .trim_matches('*')
        .trim()
        .trim_start_matches('#')
        .trim();
    // `get(..5)` rather than a slice: the text is arbitrary and a byte index
    // inside a multi-byte character would panic.
    let body = match trimmed.get(..5) {
        Some(head) if head.eq_ignore_ascii_case("phase") => trimmed[5..].trim_start(),
        _ => trimmed,
    };

    // Under bracket the `[CODE.MM] PP` form names a qualified phase (D-09). A
    // bracket lead that is not canonical (`[GSD.2] 5`, a letter suffix) names no
    // phase: the reader abstains rather than guess (D-03).
    if convention == PhaseIdConvention::Bracket && body.starts_with('[') {
        return bracket_prose_id(body);
    }

    id_at_start
        .captures(body)
        // The same trailing-punctuation trim `parse_depends_on` applies, so
        // `Phase 19.` and `Phase 19,` yield what they name.
        .map(|caps| caps[1].trim_end_matches(['.', ',']).to_string())
        .filter(|id| !id.is_empty())
}

/// The qualified key a prose field leading with a bracket names: `[GSD.01] 01:
/// Alpha review` is `GSD.01-01`, `[GSD.02] Phase 05` is `GSD.02-05`. The lead is
/// the bracket reader intro ([`BRACKET_INTRO`]'s `[CODE.MM]` and optional `Phase`
/// label) followed by the id token; `None` unless every segment is canonical
/// ([`super::phase_identity::qualified_key`]).
///
/// gsd-core's `parsePhaseFromProse` (`src/phase-id.cts:2248-2263`, v1.24.0) reads
/// a bare token only; a project's prose labels are rewritten by the bracket
/// migration (`Stopped at: [GSD.01] 01: ...`), so this is the one place gsdmm
/// reads the display form out of free text (D-09).
fn bracket_prose_id(body: &str) -> Option<String> {
    static LEAD: OnceLock<Regex> = OnceLock::new();
    let lead = LEAD.get_or_init(|| {
        Regex::new(
            r"^\[([A-Za-z][A-Za-z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})\][ \t]*(?:(?i-u:phase)\s+)?([0-9][0-9.]*[A-Za-z]?(?:\.[0-9]+)*)",
        )
        .unwrap()
    });
    let caps = lead.captures(body)?;
    super::phase_identity::qualified_key(&caps[1], &caps[2], caps[3].trim_end_matches(['.', ',']))
}

/// Whether `number` is a backlog sentinel under `convention`: the bracket rule
/// ([`super::phase_identity::is_bracket_sentinel`]) for a bracket project,
/// [`is_sentinel_phase`] for every other.
fn is_sentinel_under(convention: PhaseIdConvention, number: &str) -> bool {
    match convention {
        PhaseIdConvention::Bracket => super::phase_identity::is_bracket_sentinel(number),
        PhaseIdConvention::Legacy | PhaseIdConvention::MilestonePrefixed => {
            is_sentinel_phase(number)
        }
    }
}

/// Returns true when a phase number is a backlog sentinel that must be excluded
/// from the returned phase list (and every count).
///
/// Sentinels: `Phase 0` (pre-milestone) and `Phase 999` / `999.x` (backlog).
/// A leading alphabetic project-code prefix (`M-`, `AB-`) is stripped first so
/// only the numeric body is inspected. Ordinary decimals like `0.3` are kept.
/// Numeric, so GSD's padded spellings (`00`, `0999.1`) are sentinels too.
///
/// A milestone-prefixed `M-NN` id (`0-01`, `999-01`) is a sentinel when its
/// milestone (the leading integer) is 0 or 999 — upstream `isSentinelPhaseId`'s
/// leading-int rule, `SENTINEL_RANGES` `[0, 999]`. Legacy decimals keep the
/// local rule, so `0.3` stays a real phase. Sentinel-ness reads the same
/// leading integer under both conventions, so it needs no convention argument.
pub(crate) fn is_sentinel_phase(number: &str) -> bool {
    let n = match number.split_once('-') {
        Some((prefix, rest))
            if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_alphabetic()) =>
        {
            rest
        }
        _ => number,
    };
    match super::phase_num::PhaseNum::parse(n) {
        Some(num) => {
            num == 0 || num.major() == 999 || (num.has_milestone_segment() && num.major() == 0)
        }
        None => n == "0" || n == "999" || n.starts_with("999."),
    }
}

/// A `**Depends on**: …` line, the emphasis markers optional. Group 1 is the
/// text after the colon (for `**Depends on:** x` it starts with the closing
/// `**`).
static DEPENDS_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*\*{0,2}Depends on\*{0,2}\s*:\s*(.*)$").unwrap());

/// The text of a dependency line, or `None` for any other line and for a
/// dependency line without a value, which declares nothing either way.
fn dependency_text(line: &str) -> Option<&str> {
    let text = DEPENDS_LINE.captures(line)?.get(1)?.as_str();
    let bare = text.trim().trim_start_matches('*').trim_start();
    (!bare.is_empty()).then_some(text)
}

/// A parenthetical group, which every dependency grammar reads as prose.
static PARENTHETICAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").unwrap());

/// Whether a dependency line's text leads with Nothing or None and so declares
/// no dependencies (gsd-core #6507, `isNegatedDependencyLead`): blanks and a
/// leading `*` are skipped, then the word is matched case-insensitively and
/// whole, so `Nonesuch Phase 3` is no such lead.
fn is_negated_dependency_lead(text: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:nothing|none)\b").unwrap());
    RE.is_match(text.trim().trim_start_matches('*').trim_start())
}

/// Extract the phase identifiers declared by a `**Depends on**:` line's text,
/// for the entry whose own recognised number is `own_number`.
///
/// Two rules:
///
/// 1. **Parenthetical groups are stripped first** (Plan 20-03, threat
///    mitigation T-20-16). A qualifier is prose about ordering, not a
///    dependency — this repository's phase 20 declares `Phase 16, Phase 17,
///    Phase 19 (and Phase 22 must land before this phase closes)`, and
///    promoting `22` out of that aside would state a dependency the roadmap
///    does not. It also disarms `Nothing (no v2.0 dependencies…)`, where a
///    bare-number scan would invent a phase `2.0` from a version string.
///    **This is the one recorded divergence from gsd-core 1.15.0** (which
///    reads parentheticals): measured over this repository's ROADMAP, 1.15.0
///    gives phase 20 → 16, 17, 19, 22 while phase 22 → 15, 17, 21, 20 — a
///    20↔22 cycle that leaves both unsatisfiable — and phases 24/25 gain 15, 23,
///    14 (and 24) out of an "independent of … phases 15-23 … like Phase 14"
///    aside. Reversing a threat-register mitigation is a decision of its own,
///    so the strip stays.
/// 2. **gsd-core 1.15.0's `PHASE_DEP_REF` grammar** (`src/phase-id.cts:80`,
///    #4764, the grammar `init manager` computes `dep_phases` with): a
///    case-insensitive `phase` / `phases` keyword followed by a list of ids
///    joined by `,` / `, and` / `and` / `&`, or ranges joined by `-` / `to` /
///    `through` (hyphen only — en/em dashes are prose, as upstream). **A range
///    contributes its ENDPOINTS only** (`Phases 17-21` → 17, 21), upstream's
///    deliberate choice. The keyword is still required, because a bare number
///    in prose is indistinguishable from an identifier — dates, shas and
///    version strings stay prose. The id token is [`PHASE_ID`], so beyond
///    upstream's `\d+[A-Z]?(?:\.\d+)*` it also reads project-code-prefixed
///    ids (`Phase M-2`), which upstream skips. A value that LEADS with
///    Nothing or None is the writer's decision and declares no dependencies
///    (rule 3 below); negation prose AFTER a dependency (`Phase 3, and blocks
///    on nothing in Phases 9-11`) is still read, as upstream reads it:
///    dropping a real dependency is the dangerous direction.
///
/// 3. **A Nothing/None lead declares no dependencies** (gsd-core #6507,
///    c14e2fc57 / PR #6703, v1.24.0, `isNegatedDependencyLead` in
///    `src/phase-id.cts`, which gates `init manager`'s extraction): after
///    trimming whitespace and any leading `*`, a value whose first word is
///    `nothing` or `none`, case-insensitive with a word boundary, returns an
///    empty list before any phase is mined. The `*` strip is this build's: its
///    capture keeps the `**` of the `**Depends on:**` spelling. `Phase 9
///    (Nothing else)` and `Nonesuch Phase 3` do not lead with the word and keep
///    their phases. [`parse_build_depends_on`] keeps its own grammar (D-A12).
///    Quick task 261130-mh5, I-mh5-4.
///
/// **Under [`PhaseIdConvention::Bracket`]** the value is read by
/// [`parse_bracket_depends_on`] instead and the ids are canonical qualified keys
/// (`GSD.02-05`); custom naming keeps this grammar (RESEARCH M1: custom ids are
/// inert in a Depends-on line upstream).
///
/// **The grammar is the legacy token under every non-bracket convention.** Upstream
/// 30322c042's maintainer decision is that "dependency lists keep reading
/// `Phases 1-3` as range endpoints under every non-bracket convention", so
/// `**Depends on**: Phase 3-01` reads as `["3", "01"]` (oracle gsd-core 1.20.1
/// `dep_phases ["3","01"]`, `deps_satisfied` false). Reading `3-01` as one
/// dependency would let the driver run a phase where GSD's router emits
/// nothing; the upstream reading fails closed, and a test pins it.
///
/// The entry's own phase is never listed (#4764 self-reference), and a
/// repeated identifier appears once — both compared by [`dep_ref_key`], so
/// `Phase 8, phase 08` and `phase 12a` under `### Phase 12A:` resolve as
/// upstream resolves them. Order written is preserved and the first-written
/// spelling is kept.
fn parse_depends_on(text: &str, own_number: &str, convention: PhaseIdConvention) -> Vec<String> {
    if convention == PhaseIdConvention::Bracket {
        return parse_bracket_depends_on(text, own_number);
    }
    static REFERENCE: OnceLock<Regex> = OnceLock::new();
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    if is_negated_dependency_lead(text) {
        return Vec::new();
    }
    let reference = REFERENCE.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)\bphases?\s+({id}(?:(?:\s*,\s*(?:and\s+)?|\s+and\s+|\s*&\s*|\s+(?:to|through)\s+|\s*-\s*){id})*)",
            id = PHASE_ID
        ))
        .unwrap()
    });
    let token = TOKEN.get_or_init(|| Regex::new(PHASE_ID).unwrap());

    let without_qualifiers = PARENTHETICAL.replace_all(text, " ");
    let own = dep_ref_key(own_number);
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for caps in reference.captures_iter(&without_qualifiers) {
        for tok in token.find_iter(&caps[1]) {
            let id = tok.as_str().trim_end_matches(['.', ',']);
            if id.is_empty() {
                continue;
            }
            let key = dep_ref_key(id);
            if key == own || seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(id.to_string());
        }
    }
    out
}

/// The comparison key [`parse_depends_on`] uses for the self-reference skip
/// and the dedupe — a port of gsd-core's `init.cts` `normalizePhaseNumber`.
/// Each `.`-separated segment of the form `^(\d+)([A-Za-z]?)$` becomes its
/// digits with leading zeros stripped (an all-zero run becomes `0`) followed by
/// the letter uppercased; any other segment (`M-2`) is kept verbatim.
///
/// Leading zeros are **stripped, not parsed**, so an absurdly long digit run
/// cannot overflow. Private on purpose: it folds every segment, while
/// [`phase_key`] keeps the decimals of a letter id as written.
fn dep_ref_key(id: &str) -> String {
    id.trim()
        .split('.')
        .map(|segment| {
            let digits_end = segment
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(segment.len());
            let (digits, rest) = segment.split_at(digits_end);
            let letter_ok =
                rest.is_empty() || (rest.len() == 1 && rest.as_bytes()[0].is_ascii_alphabetic());
            if digits.is_empty() || !letter_ok {
                return segment.to_string();
            }
            let stripped = digits.trim_start_matches('0');
            let number = if stripped.is_empty() { "0" } else { stripped };
            format!("{number}{}", rest.to_ascii_uppercase())
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// The `**Depends on**` grammar of a bracket project (ADR-612): the four
/// reference kinds gsd-core's `tokenizePhaseDependencyReferences` finds, each
/// turned into the canonical qualified key (`GSD.02-05`) the phase list stores.
///
/// Port of `tokenizePhaseDependencyReferences` / `extractPhaseDependencyTokens`
/// (`src/phase-id.cts:747-872`, v1.24.0; measured as RESEARCH M2):
///
/// - **legacy**: `Phase 01`, `Phases 1 and 2` (the `PHASE_DEP_REF_SOURCE` list,
///   the token case-insensitive here, `gi` upstream);
/// - **qualified**: `[GSD.02] 01`, `[GSD.02] Phase 01, 05` (a bracket, an optional
///   `Phase` label and a token list; every list member takes that bracket). A
///   legacy token sharing the span of a qualified one is dropped;
/// - **identity**: a whitespace chunk that, after edge punctuation
///   (`` `*_([{ `` / `` `*_])}.:,; ``) is stripped, is exactly a canonical
///   `CODE.MM-PP[.SS]` (`GSD.02-05`; upstream's `parsePhaseId` is case-sensitive
///   on the code and rejects a plan or slug tail);
/// - **bare**: the whole trimmed value is one numeric token (`05`).
///
/// Tokens are sorted by position and de-duplicated; a value that LEADS with
/// Nothing or None declares no dependencies (`isNegatedDependencyLead`). A legacy
/// or bare token names a phase of the declaring phase's own milestone (`CODE.MM`
/// of `own_number`, RESEARCH Q3: every row `init.manager` emits is in the active
/// milestone). Where `own_number` is a legacy numeric id (the migration window)
/// there is no milestone to qualify with and such a token is kept as written,
/// as the non-bracket grammar keeps it.
///
/// **Abstains** (drops the token) rather than guess: a token whose key is not
/// canonical (`12A`, `05.03.07`, a milestone width `[GSD.2]` the id regex never
/// matches). A self-reference is dropped, and so is a repeat, both compared by
/// the folded identity. Parenthetical groups are stripped first, the one
/// divergence [`parse_depends_on`] documents, kept so a bracket project reads a
/// qualifier as prose exactly as the other conventions do [inferred].
fn parse_bracket_depends_on(text: &str, own_number: &str) -> Vec<String> {
    use super::phase_identity::{bracket_key, canonical_pad, qualified_key, split_canonical};

    const TOKEN: &str = r"[0-9]+[A-Za-z]?(?:\.[0-9]+)*";
    static LEGACY_REF: OnceLock<Regex> = OnceLock::new();
    static DISPLAY_REF: OnceLock<Regex> = OnceLock::new();
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    static IDENTITY: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();

    /// One found reference, before it is resolved.
    enum Found {
        /// A numeric token to qualify with the declaring phase's milestone.
        Bare(String),
        /// An already-qualified key, or `None` when its segments are not canonical.
        Key(Option<String>),
    }

    if is_negated_dependency_lead(text) {
        return Vec::new();
    }
    let list = format!(
        r"{t}(?:(?:\s*,\s*(?:and\s+)?|\s+and\s+|\s*&\s*|\s+(?:to|through)\s+|\s*-\s*){t})*",
        t = TOKEN
    );
    let legacy_ref =
        LEGACY_REF.get_or_init(|| Regex::new(&format!(r"(?i)\bphases?\s+({list})")).unwrap());
    let display_ref = DISPLAY_REF.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)\[([A-Za-z][A-Za-z0-9_]*)\.((?:[1-9][0-9]{{2,}}|[0-9]{{2}}))\][ \t]*(?:(?i-u:phase)\s+)?({list})"
        ))
        .unwrap()
    });
    let token_re = TOKEN_RE.get_or_init(|| Regex::new(TOKEN).unwrap());
    let identity = IDENTITY.get_or_init(|| {
        Regex::new(
            r"^([A-Z][A-Z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})-([1-9][0-9]{2,}|[0-9]{2})(?:\.([1-9][0-9]{2,}|[0-9]{2}))?$",
        )
        .unwrap()
    });
    let bare = BARE.get_or_init(|| Regex::new(&format!(r"^{TOKEN}$")).unwrap());

    let input = PARENTHETICAL.replace_all(text, " ").into_owned();
    let mut found: Vec<(usize, Found)> = Vec::new();
    let mut qualified_spans: Vec<(usize, usize)> = Vec::new();

    for caps in display_ref.captures_iter(&input) {
        let (code, milestone, tokens) = (&caps[1], &caps[2], caps.get(3).unwrap());
        for tok in token_re.find_iter(tokens.as_str()) {
            let start = tokens.start() + tok.start();
            qualified_spans.push((start, tokens.start() + tok.end()));
            let all_digits = tok
                .as_str()
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            let key = all_digits
                .then(|| {
                    let padded = tok
                        .as_str()
                        .split('.')
                        .map(canonical_pad)
                        .collect::<Vec<_>>()
                        .join(".");
                    qualified_key(code, milestone, &padded)
                })
                .flatten();
            found.push((start, Found::Key(key)));
        }
    }
    for caps in legacy_ref.captures_iter(&input) {
        let list = caps.get(1).unwrap();
        for tok in token_re.find_iter(list.as_str()) {
            let start = list.start() + tok.start();
            let span = (start, list.start() + tok.end());
            if !qualified_spans.contains(&span) {
                found.push((start, Found::Bare(tok.as_str().to_string())));
            }
        }
    }
    for chunk in input.split_whitespace() {
        let start = chunk.as_ptr() as usize - input.as_ptr() as usize;
        let candidate = chunk
            .trim_start_matches(['`', '*', '_', '(', '[', '{'])
            .trim_end_matches(['`', '*', '_', ']', ')', '}', '.', ':', ',', ';']);
        if let Some(caps) = identity.captures(candidate) {
            let token = match caps.get(4) {
                Some(sub) => format!("{}.{}", &caps[3], sub.as_str()),
                None => caps[3].to_string(),
            };
            found.push((start, Found::Key(qualified_key(&caps[1], &caps[2], &token))));
        }
    }
    let trimmed = input.trim();
    if bare.is_match(trimmed) {
        let start = input.find(trimmed).unwrap_or(0);
        found.push((start, Found::Bare(trimmed.to_string())));
    }
    found.sort_by_key(|(start, _)| *start);

    let own_milestone = split_canonical(own_number).map(|(milestone, _)| milestone);
    let identity_of =
        |key: &str| bracket_key(key).unwrap_or_else(|| format!("#{}", dep_ref_key(key)));
    let own = identity_of(own_number);
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<String> = Vec::new();
    for (_, reference) in found {
        let resolved = match reference {
            Found::Key(key) => key,
            Found::Bare(token) => {
                let token = token.trim_end_matches(['.', ',']);
                match &own_milestone {
                    None => (!token.is_empty()).then(|| token.to_string()),
                    Some(milestone) => {
                        let numeric = token.split('.').all(|part| {
                            !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
                        });
                        let (code, milestone) = milestone.split_once('.').unwrap_or_default();
                        numeric
                            .then(|| {
                                let padded = token
                                    .split('.')
                                    .map(canonical_pad)
                                    .collect::<Vec<_>>()
                                    .join(".");
                                qualified_key(code, milestone, &padded)
                            })
                            .flatten()
                    }
                }
            }
        };
        let Some(key) = resolved else { continue };
        let folded = identity_of(&key);
        if folded == own || seen.contains(&folded) {
            continue;
        }
        seen.push(folded);
        out.push(key);
    }
    out
}

/// Parse ROADMAP.md content and extract phase checklist items with per-phase plan counts.
///
/// Recognizes several phase-line shapes used by GSD roadmaps, one grammar
/// shared with [`parse_shipped_phases`] (see [`recognize_phase_line`]):
/// - bold checklist with a dash tail: `- [ ] **Phase N: Title** - desc`
///   (the original grammar, tried first so its captures never change)
/// - bold checklist with any other tail, or none: `- [ ] **Phase N: Title**`,
///   `- [x] **Phase N: Title** (INSERTED) - desc`, `… (3/3 plans) — done`
/// - plain checklist: `- [x] Phase N: Title — desc`
/// - parenthetical cluster tags: `- [ ] **Phase 26 (Cluster B): Title** - desc`
/// - letter-prefixed (project-code) IDs: `Phase M-2`, `Phase AB-29`
/// - under [`PhaseIdConvention::MilestonePrefixed`] only, gsd-core's `M-NN`
///   ids: `Phase 3-01: Alpha`
/// - markdown headings, colon or spaced-dash separated: `### Phase 4:
///   Visualization`, `### Phase 13 — Title` (no checkbox → `completed: false`)
/// - `<details>` / `</details>` / `<summary>` wrapper lines are transparent, so
///   phases and plans nested inside an active or unlabelled `<details>` block
///   are still counted — but **every line of a closed-milestone collapse is
///   skipped** ([`closed_milestone_lines`], GSD's own rule): those phases are
///   shipped history and go to [`parse_shipped_phases`] instead.
/// - a struck checklist line (`- [x] ~~**Phase 4: Title**~~`) retires its phase:
///   neither the line nor the phase's detail heading is listed ([`retired_id`])
/// - lines inside fenced code are ignored: a fenced example neither opens an
///   entry nor ends one nor counts as a plan item (gsd-core #5880, v1.22.0).
///
/// **Under custom naming** (`mode.custom`, `phase_naming: "custom"`) the same
/// scan also reads gsd-core's custom grammar, beside the numeric recognizers and
/// never instead of them: a `### Phase PRODUCT-BOUNDARY: Title` heading (with an
/// optional `(tag)`) declares a phase named by its title, and a checklist bullet
/// `- [x] **Phase AUTH: Login**` only carries the status of an id a heading
/// declares (a bullet declares nothing). A heading id that is legacy-shaped
/// (`2`) is left to the numeric recognizers, so a custom project whose ids are
/// all numeric reads byte-identically to a sequential one. A bare convention
/// (`PhaseIdConvention`) converts to a mode with custom reading off.
pub fn parse_roadmap_phases(content: &str, mode: impl Into<ScanMode>) -> Vec<RoadmapPhase> {
    parse_phases_in_region(content, Region::Current, mode.into())
}

/// Which part of a roadmap a phase parser reads: everything outside
/// closed-milestone collapses (the GSD-facing list), or only inside them
/// (the shipped history).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    Current,
    Closed,
}

/// Which recognizer matched a phase line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryShape {
    Checklist,
    Heading,
    Bare,
}

/// A recognized phase line. `phase` is `None` for a retired ([`retired_id`]) or
/// sentinel entry: it is not returned, yet it still ends the entry above.
struct RecognizedLine {
    phase: Option<RoadmapPhase>,
    tally: Option<PlanTally>,
    shape: EntryShape,
}

/// The opening of a checklist phase entry, shared by every recognizer so that
/// [`is_entry_line`], both phase parsers and the milestone scope agree on what
/// starts a line (gsd-core #5763 readers, #5764 writers;
/// `src/phase-entry-grammar.cts`, `docs/reference/roadmap-phase-entry.md`).
///
/// Up to the caller's tail the grammar is: line start, an optional BOM, a
/// space/tab indent, one `markers` character (`-`, or `[-*]`), a **1-4 space or
/// tab gap** (`-[ ]` is not a list item, five spaces make a code block), a
/// `[ ]` / `[x]` / `[X]` box, and any run of spaces or tabs. Anchoring at the
/// line start is what keeps `see - [ ] **Phase 1: X**` and a blockquoted
/// `> - [ ] ...` from being entries. With `capture_box` the box character is
/// capture group 1.
///
/// The indent is spaces and tabs plus the BOM, exactly upstream's grammar (I-8);
/// it was `\s*` (any Unicode whitespace) before. A caller adds [`PHASE_ENTRY_BOLD_OPEN`]
/// when its entries must be bold, after its own `(~~)?` strike slot (a local
/// extension beyond upstream, I-7).
fn phase_entry_open(markers: &str, capture_box: bool) -> String {
    let state = if capture_box { "([ xX])" } else { "[ xX]" };
    format!(r"^\x{{FEFF}}?[ \t]*{markers}[ \t]{{1,4}}\[{state}\][ \t]*")
}

/// The bold wrapper's opening token and the gap after it: `**` or `__`, then
/// spaces/tabs (`- [ ] ** Phase 6: X**` is an entry).
const PHASE_ENTRY_BOLD_OPEN: &str = r"(?:\*\*|__)[ \t]*";

/// The id of the phase a checklist line retires: the struck text starts with the
/// phase reference (`- [x] ~~**Phase 04: Delta**~~ - folded`, `- [x] ~~Phase
/// 04~~`), with an optional bold opening before it. `None` for every other line.
///
/// gsd-core's rule (`extractRetiredPhaseNumbers`, `src/state.cts`): only a struck
/// phase reference retires a phase. Struck prose in a name or a description, and a
/// struck reference to another phase later on the line, retire nothing.
fn retired_id(line: &str, convention: PhaseIdConvention) -> Option<String> {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    if !line.contains("~~") {
        return None;
    }
    let re = per_convention(&RE, convention, |id| {
        format!(
            r"{open}~~[ \t]*(?:{bold})?{intro}({id}).*?~~",
            open = phase_entry_open("[-*]", false),
            bold = PHASE_ENTRY_BOLD_OPEN,
            intro = phase_intro(convention),
            id = id
        )
    });
    let caps = re.captures(line)?;
    let number = bracket_number(convention, line, &caps, 1)?;
    Some(number.trim_end_matches(['.', ',']).to_string())
}

/// R1, the original bold checklist grammar. Groups: 1=checkbox,
/// 2=strike-open (`~~`), 3=id, 4=name, 5=strike-close (`~~`), 6=description.
///
/// Anchored on [`phase_entry_open`] (#5763); it was an unanchored `- [x] `
/// pattern. Keeps the `-` marker only (I-9): `*` bullets have always gone to
/// [`bold_checkbox_re`], whose [`split_bold_tail`] strips a `--` separator
/// differently (`desc`, not `- desc`), so moving them here would change
/// captures. It closes on `**` only: a `__` wrapper closes only at the end of
/// the line and so never has this grammar's dash tail.
fn checklist_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        format!(
            r"{open}(~~)?{bold}{intro}({id})(?:\s*\([^)]*\))?:\s*(.+?)\*\*(~~)?\s*[-\x{{2014}}]\s*(.*)",
            open = phase_entry_open("-", true),
            bold = PHASE_ENTRY_BOLD_OPEN,
            intro = phase_intro(convention),
            id = id
        )
    })
}

/// R2, a bold checklist line whose tail is not a dash description — nothing,
/// a `(TAG)`, a plan tally. Anchored. Groups as [`checklist_re`], 6=the tail.
///
/// The wrapper closes on `**` anywhere, or on `__` only at the end of the line
/// so a name holding `__init__` is not cut short (upstream's
/// `PHASE_ENTRY_BOLD_CLOSE_SRC`). The `regex` crate has no lookahead, so the
/// `__` close consumes its trailing blanks and asserts `$`; groups 5 and 6 then
/// match empty.
fn bold_checkbox_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        format!(
            r"{open}(~~)?{bold}{intro}({id})(?:\s*\([^)]*\))?:\s*(.+?)(?:\*\*|__[ \t]*$)(~~)?(.*)$",
            open = phase_entry_open("[-*]", true),
            bold = PHASE_ENTRY_BOLD_OPEN,
            intro = phase_intro(convention),
            id = id
        )
    })
}

/// R5, a bare `Phase 01: Name (3 plans, complete)` line — this repository's
/// own v1.0-v1.2 shape. Consulted ONLY inside a closed collapse: anywhere
/// else a bare line is prose. Groups: 1=id, 2=the text after the colon.
fn bare_phase_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        format!(
            r"^\s*{intro}({id})(?:\s*\([^)]*\))?:\s+(.+?)\s*$",
            intro = phase_intro(convention),
            id = id
        )
    })
}

/// Whether `line` opens (or, retired, still bounds) a phase entry in `region`.
fn is_entry_line(line: &str, region: Region, convention: PhaseIdConvention) -> bool {
    checklist_re(convention).is_match(line)
        || bold_checkbox_re(convention).is_match(line)
        || plain_checkbox_re(convention).is_match(line)
        || phase_heading_re(convention).is_match(line)
        || (region == Region::Closed && bare_phase_re(convention).is_match(line))
}

/// The one phase-line grammar both channels share. Recognizers are tried in
/// order — R1 [`checklist_re`], R2 [`bold_checkbox_re`], R3
/// [`plain_checkbox_re`], headings [`phase_heading_re`], and in the closed
/// region only R5 [`bare_phase_re`] — so an original-grammar line keeps its
/// captures exactly. Only R2, R3 and R5 read a plan tally.
fn recognize_phase_line(
    line: &str,
    region: Region,
    convention: PhaseIdConvention,
) -> Option<RecognizedLine> {
    let entry = |number: &str,
                 name: String,
                 description: String,
                 completed: bool,
                 retired: bool,
                 tally: Option<PlanTally>,
                 shape: EntryShape| {
        let number = number.to_string();
        let phase = (!retired && !is_sentinel_under(convention, &number)).then(|| RoadmapPhase {
            number,
            name,
            description,
            completed,
            total_plans: 0,
            completed_plans: 0,
            depends_on: Vec::new(),
        });
        RecognizedLine {
            phase,
            tally,
            shape,
        }
    };

    // A line that opens an entry but names no phase (a malformed bracket id):
    // not returned, yet it still ends the entry above it.
    let dropped = |shape: EntryShape| RecognizedLine {
        phase: None,
        tally: None,
        shape,
    };

    if let Some(caps) = checklist_re(convention).captures(line) {
        let retired = retired_id(line, convention).is_some();
        let Some(number) = bracket_number(convention, line, &caps, 3) else {
            return Some(dropped(EntryShape::Checklist));
        };
        return Some(entry(
            &number,
            caps[4].trim().to_string(),
            caps[6].trim().to_string(),
            &caps[1] != " ",
            retired,
            None,
            EntryShape::Checklist,
        ));
    }
    if let Some(caps) = bold_checkbox_re(convention).captures(line) {
        let retired = retired_id(line, convention).is_some();
        let (tags, description, tally) = split_bold_tail(&caps[6]);
        let mut name = caps[4].trim().to_string();
        for tag in tags {
            name.push(' ');
            name.push_str(&tag);
        }
        let Some(number) = bracket_number(convention, line, &caps, 3) else {
            return Some(dropped(EntryShape::Checklist));
        };
        return Some(entry(
            &number,
            name,
            description,
            &caps[1] != " ",
            retired,
            tally,
            EntryShape::Checklist,
        ));
    }
    if let Some(caps) = plain_checkbox_re(convention).captures(line) {
        let retired = retired_id(line, convention).is_some();
        let (name, description, tally) = split_summary_rest(&caps[4]);
        let Some(number) = bracket_number(convention, line, &caps, 3) else {
            return Some(dropped(EntryShape::Checklist));
        };
        return Some(entry(
            &number,
            name,
            description,
            &caps[1] != " ",
            retired,
            tally,
            EntryShape::Checklist,
        ));
    }
    if let Some(caps) = phase_heading_re(convention).captures(line) {
        let Some(number) = bracket_number(convention, line, &caps, 1) else {
            return Some(dropped(EntryShape::Heading));
        };
        // `###`-style headings carry no checkbox and no inline description.
        return Some(entry(
            &number,
            caps[2].trim().to_string(),
            String::new(),
            false,
            false,
            None,
            EntryShape::Heading,
        ));
    }
    if region == Region::Closed {
        if let Some(caps) = bare_phase_re(convention).captures(line) {
            let (name, description, tally) = split_summary_rest(&caps[2]);
            let completed = tally.is_some_and(|t| t.says_complete);
            let Some(number) = bracket_number(convention, line, &caps, 1) else {
                return Some(dropped(EntryShape::Bare));
            };
            return Some(entry(
                &number,
                name,
                description,
                completed,
                false,
                tally,
                EntryShape::Bare,
            ));
        }
    }
    None
}

/// The phase entries of one region of a roadmap: every recognized line in
/// the region opens an entry that runs to the next entry line, the next build
/// phase heading or the edge of the region. Inside it, plan-checklist lines are
/// counted and the first `**Depends on**:` line with a value is read, whatever
/// it says. Plan counts are the per-field max of the
/// line's tally and the scanned items. A heading is complete only in the
/// closed region, and only when it lists plans and every one is checked.
fn parse_phases_in_region(content: &str, region: Region, mode: ScanMode) -> Vec<RoadmapPhase> {
    let convention = mode.convention;
    // The phase part of a plan filename may be decimal: an inserted phase's
    // plans are `07.1-01-PLAN.md`, and `\d+-` alone never counted them. It
    // may carry a letter too (`12A-01-PLAN.md`, `23A.1.2-01-PLAN.md`), the
    // same token [`PHASE_ID`] recognises in the phase line itself.
    let plan_re = plan_checklist_re(convention);

    let lines: Vec<&str> = content.lines().collect();
    let closed = closed_milestone_lines(&lines);
    let fenced = fenced_line_mask(&lines);
    let in_region = |i: usize| closed[i] == (region == Region::Closed);
    let mut phases: Vec<RoadmapPhase> = Vec::new();
    // The phases with a checklist line that is not struck.
    let mut listed: HashSet<String> = HashSet::new();
    // Custom naming adds a pass beside the numeric recognizers (never instead).
    let custom = mode.custom.then(|| CustomScan::new(&lines, &fenced));

    for (i, line) in lines.iter().enumerate() {
        if !in_region(i) || fenced[i] {
            continue;
        }
        let Some(recognized) = recognize_phase_line(line, region, convention)
            .or_else(|| custom.as_ref().and_then(|c| c.recognize(line)))
        else {
            continue;
        };
        let Some(mut phase) = recognized.phase else {
            continue;
        };
        if recognized.shape == EntryShape::Checklist {
            listed.insert(merge_key(&phase.number, mode.custom));
        }

        // Scan subsequent lines for plan items. `<details>`/`</details>`/
        // `<summary>` lines match no recognizer, so inside one region they
        // are transparent; the region's edge ends the entry, so a plan item
        // in a closed collapse is never credited to a live phase above it.
        let (mut scanned_total, mut scanned_done) = (0u32, 0u32);
        let mut depends_seen = false;
        for (j, l) in lines.iter().enumerate().skip(i + 1) {
            if !in_region(j) {
                break;
            }
            if fenced[j] {
                continue;
            }
            // A build phase is no GSD phase, but its dependency line and plan
            // rows are its own ([`parse_planned_build_phases`]).
            if is_entry_line(l, region, convention)
                || build_heading_re().is_match(l)
                || custom.as_ref().is_some_and(|c| c.is_entry(l))
            {
                break;
            }
            if let Some(plan_caps) = plan_re.captures(l) {
                scanned_total += 1;
                if &plan_caps[1] != " " {
                    scanned_done += 1;
                }
            } else if let Some(done) = custom.as_ref().and_then(|c| c.plan_row(l, &phase.number)) {
                scanned_total += 1;
                if done {
                    scanned_done += 1;
                }
            }
            // The first dependency line with a value wins, also when it says
            // Nothing and so leaves the list empty. Only the `## Phase Details`
            // copy of a phase carries one; the summary checklist copy stops at
            // the next entry, and `merge_duplicate_phases` takes the detail
            // copy's list.
            if !depends_seen {
                if let Some(text) = dependency_text(l) {
                    depends_seen = true;
                    phase.depends_on = parse_depends_on(text, &phase.number, convention);
                }
            }
        }
        let (tally_total, tally_done) = recognized.tally.map_or((0, 0), |t| (t.total, t.completed));
        phase.total_plans = scanned_total.max(tally_total);
        phase.completed_plans = scanned_done.max(tally_done);
        if region == Region::Closed && recognized.shape == EntryShape::Heading {
            phase.completed = phase.total_plans > 0 && phase.completed_plans == phase.total_plans;
        }
        phases.push(phase);
    }

    let mut merged = merge_duplicate_phases(phases, mode.custom);
    if region == Region::Current {
        // Retiring a phase strikes its checklist line and leaves its detail
        // heading as it was; gsd-core leaves such a phase out of its totals. A
        // phase that also has a checklist line of its own is live: its number
        // was used again.
        let retired: HashSet<String> = lines
            .iter()
            .enumerate()
            .filter(|(i, _)| in_region(*i) && !fenced[*i])
            .filter_map(|(_, line)| {
                retired_id(line, convention)
                    .or_else(|| custom.as_ref().and_then(|c| c.retired_id(line)))
            })
            .map(|id| merge_key(&id, mode.custom))
            .filter(|key| !listed.contains(key))
            .collect();
        merged.retain(|p| !retired.contains(&merge_key(&p.number, mode.custom)));
    }
    merged
}

/// A plan-checklist item, `- [x] 07.1-01-PLAN.md …` or a bare `- [ ] PLAN.md`.
/// Group 1 is the checkbox. The phase part of the optional `NN-NN-` prefix is
/// `\d+[A-Za-z]?(?:\.\d+)*`, so a letter-suffixed phase's `12A-01-PLAN.md` and
/// `23A.1.2-01-PLAN.md` items count.
///
/// The number may end in a colon instead: `- [x] 01-01: Brief description` is
/// the row of gsd-core's roadmap template (`templates/roadmap.md`), and
/// `phase complete` ticks it as well (`src/roadmap.cts`). `- [ ] 10-12 call` is
/// no plan row.
///
/// **Under [`PhaseIdConvention::MilestonePrefixed`]** the phase part may carry
/// the `M-NN` segment too (`(?:-\d+)?` right after the leading digit run), so
/// `03-01-01-PLAN.md` counts.
///
/// [inferred] Upstream has no roadmap plan-row counter: its plan counts come
/// from disk (`roadmap.cts:812`, `init.cts:3152`). It does recognise plan rows
/// by the literal disk filename (`roadmap.cts:1810-1815`, `core-utils.cts:575`)
/// and its writers emit `03-01-01-PLAN.md` rows for M-NN phases, so this local
/// counter reads the filename upstream writes.
fn plan_checklist_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |_| {
        match convention {
        PhaseIdConvention::Legacy => {
            r"^\s*- \[([ xX])\] (?:\d+[A-Za-z]?(?:\.\d+)*-\d+(?::|-PLAN\.md)|PLAN\.md)".to_string()
        }
        PhaseIdConvention::MilestonePrefixed => {
            r"^\s*- \[([ xX])\] (?:\d+(?:-\d+)?[A-Za-z]?(?:\.\d+)*-\d+(?::|-PLAN\.md)|PLAN\.md)".to_string()
        }
        // Bracket: the legacy row, or the milestone-qualified one
        // (`GSD.02-05-01-PLAN.md`) a bracket project's writers emit.
        PhaseIdConvention::Bracket => {
            r"^\s*- \[([ xX])\] (?:(?:[A-Za-z][A-Za-z0-9_]*\.[0-9]+-)?\d+[A-Za-z]?(?:\.\d+)*-\d+(?::|-PLAN\.md)|PLAN\.md)"
                .to_string()
        }
    }
    })
}

/// The key two spellings of one phase share, see [`merge_duplicate_phases`].
fn merge_key(number: &str, custom: bool) -> String {
    if custom && is_custom_shaped(number) {
        custom_fold(number)
    } else {
        phase_key(number)
    }
}

/// Collapse repeated sightings of the same phase number into one entry.
///
/// A standard GSD 1.8.0 ROADMAP.md describes every phase twice: once in the
/// summary checklist near the top (`- [x] **Phase 4: Title** - desc`) and once
/// under `## Phase Details` (`### Phase 4: Title`, with the plan items beneath
/// it). Without this step the Phases pane lists each phase twice, and the two
/// copies disagree — the checklist copy reports `total_plans: 0` because the
/// next line is another header, while the detail copy carries the real counts.
///
/// Phases are keyed by `number` alone; that is already the identity key the
/// caller uses when building `phase_disk_statuses`. Merge rule per field:
/// - `completed` — logical OR (any checked copy marks the phase complete)
/// - `name`, `description` — first non-empty value wins (the heading form
///   carries no description, so the checklist text survives)
/// - `total_plans`, `completed_plans` — max (the copy that actually scanned the
///   plan list wins over the one that stopped at the next header)
/// - `depends_on` — first non-empty value wins (only the detail copy sees the
///   `**Depends on**:` line)
///
/// First-seen order is preserved, and the pass is O(n) — no nested scan.
///
/// **"Prefer the richer entry" is honoured field by field, never wholesale**
/// (quick 260926-fi9): the detail heading's plans (max) and dependencies (only
/// it has them) win, the checkbox fills completion (OR), and the checklist
/// description fills the heading's empty one. The name stays first-non-empty
/// rather than switching to the heading's, because this repository's phases 15
/// and 17 title their checklist line and their detail heading differently, and
/// switching would rename them.
///
/// **Keyed pad-insensitively** ([`super::phase_num::phase_key`]): GSD writes an
/// inserted phase as `Phase 7.1` in the checklist and `### Phase 07.1:` in its
/// details heading, and keying on the raw text listed it twice — one row with
/// the checklist's name and no directory, one with the detail's plans. The
/// first-seen spelling is kept as the row's `number`.
///
/// Under custom naming (`custom`) a custom-shaped id is keyed by its
/// [`custom_fold`] instead (`AUTH` and `auth` are one phase, and the first-seen
/// spelling is kept); every other id keeps the [`phase_key`] key, so a numeric
/// id merges exactly as before.
fn merge_duplicate_phases(phases: Vec<RoadmapPhase>, custom: bool) -> Vec<RoadmapPhase> {
    let mut merged: Vec<RoadmapPhase> = Vec::with_capacity(phases.len());
    let mut index: HashMap<String, usize> = HashMap::new();

    for phase in phases {
        let key = merge_key(&phase.number, custom);
        match index.get(&key) {
            Some(&at) => {
                let existing = &mut merged[at];
                existing.completed |= phase.completed;
                if existing.name.is_empty() {
                    existing.name = phase.name;
                }
                if existing.description.is_empty() {
                    existing.description = phase.description;
                }
                existing.total_plans = existing.total_plans.max(phase.total_plans);
                existing.completed_plans = existing.completed_plans.max(phase.completed_plans);
                // Same rule as `name`/`description`: first non-empty wins. The
                // checklist copy never carries a dependency line, so this is
                // what lets the `## Phase Details` copy's declaration survive.
                if existing.depends_on.is_empty() {
                    existing.depends_on = phase.depends_on;
                }
            }
            None => {
                index.insert(key, merged.len());
                merged.push(phase);
            }
        }
    }

    merged
}

/// One flag per line: `true` when the line lies inside a **closed-milestone**
/// `<details>` block, its `<details>` and `</details>` lines included.
///
/// **A port of GSD's own rule** (`gsd-core/bin/lib/roadmap-parser.cjs`,
/// `stripClosedMilestoneDetails` / `isClosedMilestoneHeading`): a block is
/// closed when its first `<summary>…</summary>` text carries a closed marker
/// (`CLOSED`, `ARCHIVED`, `ABANDONED`, `SHIPPED`, `FAILED`, `✅`, `🗄`) and no
/// active marker (`STARTED`, `ACTIVE`, `WIP`, `in progress`, `🚧`, `🔄`). GSD
/// strips exactly these blocks before it enumerates phases, which is why
/// [`parse_roadmap_phases`] must not see their lines and
/// [`parse_shipped_phases`] reads only them.
///
/// A block without a summary, and a block with no terminating `</details>`,
/// is not closed — GSD's pattern matches neither. Nesting is tracked with a
/// stack, so a closed outer block covers everything inside it.
fn closed_milestone_lines(lines: &[&str]) -> Vec<bool> {
    static OPEN: OnceLock<Regex> = OnceLock::new();
    static CLOSE: OnceLock<Regex> = OnceLock::new();
    static SUMMARY: OnceLock<Regex> = OnceLock::new();
    static CLOSED_MARKER: OnceLock<Regex> = OnceLock::new();
    static ACTIVE_MARKER: OnceLock<Regex> = OnceLock::new();
    let open = OPEN.get_or_init(|| Regex::new(r"(?i)<details\b").unwrap());
    let close = CLOSE.get_or_init(|| Regex::new(r"(?i)</details>").unwrap());
    let summary =
        SUMMARY.get_or_init(|| Regex::new(r"(?i)<summary[^>]*>([^<]*)</summary>").unwrap());
    let closed_marker = CLOSED_MARKER.get_or_init(|| {
        Regex::new(r"(?i)\b(?:CLOSED|ARCHIVED|ABANDONED|SHIPPED|FAILED)\b|\x{2705}|\x{1F5C4}")
            .unwrap()
    });
    let active_marker = ACTIVE_MARKER.get_or_init(|| {
        Regex::new(r"(?i)\b(?:STARTED|ACTIVE|WIP)\b|in\s+progress|\x{1F6A7}|\x{1F504}").unwrap()
    });

    let mut flags = vec![false; lines.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        for _ in open.find_iter(line) {
            stack.push(i);
        }
        for _ in close.find_iter(line) {
            let Some(start) = stack.pop() else {
                continue;
            };
            let block = lines[start..=i].join("\n");
            let is_closed = summary.captures(&block).is_some_and(|caps| {
                closed_marker.is_match(&caps[1]) && !active_marker.is_match(&caps[1])
            });
            if is_closed {
                flags[start..=i].fill(true);
            }
        }
    }
    flags
}

/// A plan tally written after a phase title: `(6/6 plans)`, `(3 plans,
/// complete)`, `(1 plan)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlanTally {
    completed: u32,
    total: u32,
    /// The tally itself says the phase is finished (`complete`, `completed`,
    /// `done`) — only the `N plans, …` form can.
    says_complete: bool,
}

fn plan_tally_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\((\d+)/(\d+) plans?\)|\((\d+) plans?(?:,\s*(complete|completed|done))?\)")
            .unwrap()
    })
}

fn read_tally(caps: &regex::Captures<'_>) -> PlanTally {
    let num = |i: usize| {
        caps.get(i)
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .unwrap_or(0)
    };
    if caps.get(1).is_some() {
        PlanTally {
            completed: num(1),
            total: num(2),
            says_complete: false,
        }
    } else {
        let total = num(3);
        let says_complete = caps.get(4).is_some();
        PlanTally {
            completed: if says_complete { total } else { 0 },
            total,
            says_complete,
        }
    }
}

/// A spaced title/description separator: ` -- `, ` - `, ` – `, ` — `.
fn spaced_separator_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+(?:--|[-\x{2013}\x{2014}])\s+").unwrap())
}

/// Strip one leading separator (`--`, `-`, `–`, `—`, `:`) and collapse
/// whitespace runs.
fn tidy_description(text: &str) -> String {
    collapse_whitespace(strip_separator(text))
}

/// `text` without leading whitespace and one leading separator (`--`, `-`,
/// `–`, `—`, `:`).
fn strip_separator(text: &str) -> &str {
    let t = text.trim_start();
    t.strip_prefix("--")
        .or_else(|| t.strip_prefix(['-', '\u{2013}', '\u{2014}', ':']))
        .unwrap_or(t)
}

/// Whitespace runs collapsed to one space, trimmed.
fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Split the text after a non-bold `Phase N:` into `(name, description,
/// tally)`. The name ends at the earliest plan tally or spaced separator;
/// the description is the rest with the first tally removed and one leading
/// separator stripped. With neither, the whole text is the name.
fn split_summary_rest(rest: &str) -> (String, String, Option<PlanTally>) {
    let tally = plan_tally_re().captures(rest);
    let tally_span = tally
        .as_ref()
        .and_then(|c| c.get(0))
        .map(|m| (m.start(), m.end()));
    let sep_start = spaced_separator_re().find(rest).map(|m| m.start());
    let cut = match (tally_span.map(|(s, _)| s), sep_start) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return (rest.trim().to_string(), String::new(), None),
    };
    let name = rest[..cut].trim().to_string();
    let remainder = match tally_span {
        Some((s, e)) => format!("{} {}", &rest[cut..s], &rest[e..]),
        None => rest[cut..].to_string(),
    };
    (
        name,
        tidy_description(&remainder),
        tally.as_ref().map(read_tally),
    )
}

/// R3, the plain (non-bold) checkbox phase line GSD's `complete-milestone`
/// workflow writes: `- [x] Phase 1: Name (2/2 plans) — completed D`. Opens on
/// [`phase_entry_open`], so `- [ ]Phase 1: Name` (no gap after the box) counts.
/// Groups: 1=checkbox, 2=strike-open, 3=id, 4=the text after the colon.
fn plain_checkbox_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        format!(
            r"{open}(~~)?{intro}({id})(?:\s*\([^)]*\))?:\s+(.+?)\s*$",
            open = phase_entry_open("[-*]", true),
            intro = phase_intro(convention),
            id = id
        )
    })
}

/// Split the tail after a bold `**Phase N: Title**` into `(tags,
/// description, tally)`. Leading parenthetical groups are read first: a plan
/// tally sets the counts, any other `(TAG)` is returned to be appended to the
/// name (so mailbot's `**Phase 03.1: X** (INSERTED) - d` and its `### Phase
/// 03.1: X (INSERTED)` heading spell one name). Then one leading separator is
/// stripped; a tally later in the tail is read and removed as well.
fn split_bold_tail(tail: &str) -> (Vec<String>, String, Option<PlanTally>) {
    let tally_re = plan_tally_re();
    let mut rest = tail.trim_start();
    let mut tags: Vec<String> = Vec::new();
    let mut tally: Option<PlanTally> = None;
    while rest.starts_with('(') {
        let Some(end) = rest.find(')') else {
            break;
        };
        let group = &rest[..=end];
        let whole_tally = tally_re.captures(group).filter(|c| {
            c.get(0)
                .is_some_and(|m| m.start() == 0 && m.end() == group.len())
        });
        match whole_tally {
            Some(caps) if tally.is_none() => tally = Some(read_tally(&caps)),
            _ => tags.push(group.to_string()),
        }
        rest = rest[end + 1..].trim_start();
    }
    let mut description = strip_separator(rest).to_string();
    if tally.is_none() {
        if let Some(caps) = tally_re.captures(&description) {
            let span = caps.get(0).map(|m| m.range());
            tally = Some(read_tally(&caps));
            if let Some(span) = span {
                description.replace_range(span, " ");
            }
        }
    }
    (tags, collapse_whitespace(&description), tally)
}

/// The phases a roadmap lists inside **closed-milestone** `<details>`
/// collapses — the shipped history GSD's `complete-milestone` folds away.
/// Display-only.
///
/// **Deliberately separate from [`parse_roadmap_phases`].** GSD strips these
/// blocks before it counts phases (see [`closed_milestone_lines`]), so they
/// are not GSD phases: in the GSD-facing list an archived phase with no
/// directory would infer `NoDirectory`, take the current-phase cell, and
/// become a legal driver target. The two parsers share one grammar
/// ([`recognize_phase_line`]) and split the roadmap by region, not by shape —
/// this one reads only closed lines, where a bare `Phase 01: Name (3 plans,
/// complete)` line is recognized too.
///
/// `completed` comes from the checkbox; a bare line is complete iff its tally
/// says so, a heading iff it lists plans and all are checked. Plan counts are
/// the per-field max of the line's tally and the plan items listed below it.
/// Retired ([`retired_id`]) and sentinel ids are excluded. Duplicates merge as in
/// [`parse_roadmap_phases`].
pub fn parse_shipped_phases(content: &str, mode: impl Into<ScanMode>) -> Vec<RoadmapPhase> {
    parse_phases_in_region(content, Region::Closed, mode.into())
}

/// The `#### Build phase N (Milestone M): Title` heading a roadmap uses for a
/// placeholder phase of a planned milestone (ttbook's shape). Groups: 1=id,
/// 2=title. Level 2-4, case-insensitive, the parenthetical optional.
///
/// **Not a GSD phase heading.** GSD's recogniser wants `Phase` right after the
/// hashes (an optional `[...]` tag aside), so `Build ` in between keeps these
/// out of every count GSD makes — which is why [`parse_roadmap_phases`] must not
/// match them either and they are returned by [`parse_planned_build_phases`]
/// instead.
fn build_heading_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)^\s*#{{2,4}}\s+Build\s+phase\s+({id})(?:\s*\([^)]*\))?:\s+(.+?)\s*$",
            id = PHASE_ID
        ))
        .unwrap()
    })
}

/// Any markdown heading line (level 1-6): the end of a phase entry for the
/// readers that scope "inside the entry" by heading.
fn any_heading_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*#{1,6}[ \t]").unwrap())
}

/// An ordinary GSD phase-entry heading, `## / ### / #### Phase N: Title`, with
/// an optional parenthetical tag before the colon. Group 1 is the id, group 2
/// the title. **One grammar** shared by [`parse_roadmap_phases`],
/// [`parse_phase_goals`] and [`phase_section`], so the phase list, the Roadmap
/// tab's goals and the Backlog tab's content cannot disagree about which lines
/// open an entry.
///
/// The separator may also be a **spaced** dash (`### Phase 13 — Title`, `-`,
/// `–`, `--`). Spaced, so `### Phase 3 Implementation Scope` stays prose.
///
/// Only a real level 2-4 ATX heading opens an entry: at most three leading
/// spaces (CommonMark), so a four-space-indented, blockquoted, `#####` or
/// no-space line is prose. A heading inside fenced code is excluded by the
/// callers through [`fenced_line_mask`]. A port of gsd-core #5880 / PR #6291
/// (v1.22.0, `tokenizeHeadings`).
fn phase_heading_re(convention: PhaseIdConvention) -> &'static Regex {
    static RE: [OnceLock<Regex>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    per_convention(&RE, convention, |id| {
        // Under bracket the separator is the colon only: upstream's heading scan
        // is `…<token><tag>:\s*(title)` (`buildPhaseHeadingScanRegex`,
        // `src/phase-id.cts:475-484`, v1.24.0), so the spaced-dash form
        // (`### [GSD.02] 06 - Name`) is no phase (a declaration-only scan there).
        let separator = match convention {
            PhaseIdConvention::Bracket => r"(?::\s*)",
            PhaseIdConvention::Legacy | PhaseIdConvention::MilestonePrefixed => {
                r"(?::\s+|\s+(?:--|[-\x{2013}\x{2014}])\s+)"
            }
        };
        format!(
            r"^ {{0,3}}#{{2,4}}[ \t]+{intro}({id})(?:\s*\([^)]*\))?{separator}(.+?)\s*$",
            intro = phase_intro(convention),
            id = id,
            separator = separator
        )
    })
}

/// A markdown thematic break (`---`, `***`, `___`, spaced or not).
fn thematic_break_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^ {0,3}(?:(?:-[ \t]*){3,}|(?:\*[ \t]*){3,}|(?:_[ \t]*){3,})$").unwrap()
    })
}

/// The number of leading `#` of a heading line.
fn heading_level(line: &str) -> usize {
    line.trim_start().bytes().take_while(|b| *b == b'#').count()
}

/// Whether text opens with a fence marker (```` ``` ```` or `~~~`). Only for the
/// text on a goal's label line; which lines are fenced code is
/// [`fenced_line_mask`]'s answer.
fn is_fence_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```") || trimmed.starts_with("~~~")
}

/// Extract the phase identifiers a build-phase entry's `**Depends on**:` line
/// declares. Applied ONLY inside a build-phase entry; [`parse_depends_on`]
/// stays the grammar for every GSD phase. The two differ on ranges: the GSD
/// grammar reads a range's ENDPOINTS only (gsd-core 1.15.0 parity, #4764),
/// while this build-phase grammar EXPANDS a range against the known ids.
///
/// Parentheticals are stripped first, as [`parse_depends_on`] does. Then four
/// forms are accepted: `Build phase N`, `Build phases A, B[, C]`,
/// `Build phases A-B` (hyphen, en or em dash) and the ordinary `Phase N`. A
/// range expands to every id in `known_ids` whose [`PhaseNum`] lies inside it
/// inclusively, in numeric order — **bounded by the known ids, never by the
/// numeric span**, so `Build phases 1-999999999` invents nothing and allocates
/// nothing extra (T-24-02). A repeated id (pad-insensitively) appears once, in
/// first-written order.
fn parse_build_depends_on(text: &str, known_ids: &[String]) -> Vec<String> {
    static REF: OnceLock<Regex> = OnceLock::new();
    static RANGE: OnceLock<Regex> = OnceLock::new();
    static SINGLE: OnceLock<Regex> = OnceLock::new();
    let reference = REF.get_or_init(|| {
        let item = format!(r"{id}(?:\s*[-\x{{2013}}\x{{2014}}]\s*{id})?", id = PHASE_ID);
        Regex::new(&format!(
            r"(?:(?i:build\s+phases?)|Phase)\s+({item}(?:\s*,\s*{item})*)",
            item = item
        ))
        .unwrap()
    });
    let range = RANGE.get_or_init(|| {
        Regex::new(&format!(
            r"^({id})\s*[-\x{{2013}}\x{{2014}}]\s*({id})$",
            id = PHASE_ID
        ))
        .unwrap()
    });
    let single = SINGLE.get_or_init(|| Regex::new(&format!(r"^({id})$", id = PHASE_ID)).unwrap());

    let without_qualifiers = PARENTHETICAL.replace_all(text, " ");
    let mut out: Vec<String> = Vec::new();
    fn push(id: String, out: &mut Vec<String>) {
        if !id.is_empty() && !out.iter().any(|seen| phase_key(seen) == phase_key(&id)) {
            out.push(id);
        }
    }
    for caps in reference.captures_iter(&without_qualifiers) {
        for item in caps[1].split(',') {
            let item = item.trim().trim_end_matches(['.', ',']);
            if let Some(r) = range.captures(item) {
                let (Some(lo), Some(hi)) = (PhaseNum::parse(&r[1]), PhaseNum::parse(&r[2])) else {
                    continue;
                };
                let mut inside: Vec<(PhaseNum, &String)> = known_ids
                    .iter()
                    .filter_map(|k| PhaseNum::parse(k).map(|n| (n, k)))
                    .filter(|(n, _)| lo <= *n && *n <= hi)
                    .collect();
                inside.sort_by(|a, b| a.0.cmp(&b.0));
                for (_, k) in inside {
                    push(k.clone(), &mut out);
                }
            } else if let Some(s) = single.captures(item) {
                push(s[1].to_string(), &mut out);
            }
        }
    }
    out
}

/// The placeholder phases a roadmap declares as `#### Build phase N
/// (Milestone M): Title` headings (D-A12), one [`RoadmapPhase`] per heading.
///
/// Each entry runs to the next markdown heading of any level; inside it,
/// plan-checklist lines count toward `total_plans` / `completed_plans` and the
/// first `**Depends on**:` line with a value is read by the build-phase dependency grammar
/// (`Build phases 8-13` expands against the ids [`parse_roadmap_phases`] and
/// this function see). `completed` is always `false` and `description` empty.
/// Lines inside fenced code are ignored, as in [`parse_roadmap_phases`].
///
/// **Display-only, kept apart from [`parse_roadmap_phases`].** GSD does not
/// count these headings, so merging them into the GSD phase list would let the
/// driver router and the frontier target a phase GSD does not know exists.
pub fn parse_planned_build_phases(content: &str, mode: impl Into<ScanMode>) -> Vec<RoadmapPhase> {
    let mode = mode.into();
    let convention = mode.convention;
    let plan_re = plan_checklist_re(convention);
    let heading = build_heading_re();
    let any_heading = any_heading_re();

    let lines: Vec<&str> = content.lines().collect();
    let fenced = fenced_line_mask(&lines);
    // (phase, its dependency-line text) — resolved once every id is known.
    let mut entries: Vec<(RoadmapPhase, Option<String>)> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if fenced[i] {
            continue;
        }
        let Some(caps) = heading.captures(line) else {
            continue;
        };
        let number = caps[1].trim_end_matches(['.', ',']).to_string();
        if is_sentinel_phase(&number) {
            continue;
        }
        let mut phase = RoadmapPhase {
            number,
            name: caps[2].trim().to_string(),
            description: String::new(),
            completed: false,
            total_plans: 0,
            completed_plans: 0,
            depends_on: Vec::new(),
        };
        let mut depends: Option<String> = None;
        for (j, l) in lines.iter().enumerate().skip(i + 1) {
            if fenced[j] {
                continue;
            }
            if any_heading.is_match(l) {
                break;
            }
            if let Some(plan_caps) = plan_re.captures(l) {
                phase.total_plans += 1;
                if &plan_caps[1] != " " {
                    phase.completed_plans += 1;
                }
            }
            if depends.is_none() {
                depends = dependency_text(l).map(str::to_string);
            }
        }
        entries.push((phase, depends));
    }
    if entries.is_empty() {
        return Vec::new();
    }

    let mut known_ids: Vec<String> = parse_roadmap_phases(content, mode)
        .into_iter()
        .map(|p| p.number)
        .collect();
    known_ids.extend(entries.iter().map(|(p, _)| p.number.clone()));

    let phases = entries
        .into_iter()
        .map(|(mut phase, depends)| {
            if let Some(text) = depends {
                phase.depends_on = parse_build_depends_on(&text, &known_ids);
            }
            phase
        })
        .collect();
    merge_duplicate_phases(phases, mode.custom)
}

/// Every phase's goal, keyed by [`phase_key`] (D-A03). Display-only.
///
/// Walks every ordinary `## Phase N: Title` heading (the shape
/// [`parse_roadmap_phases`] reads) and every `#### Build phase N` heading;
/// inside each entry — up to the next markdown heading of any level — the first
/// goal label (`**Goal**: text`, `**Goal:** text`, `**Goal** text`,
/// case-insensitive) opens the goal. An empty goal is skipped; the first entry
/// for a key wins, so `### Phase 07:` and a later `### Phase 7:` do not
/// overwrite each other.
///
/// **A renumbered phase never shows the goal of its shipped namesake.** The goal
/// of an entry in a shipped collapse ([`closed_milestone_lines`]) counts only
/// when no live phase, build phases included, holds its key. One map is enough,
/// because the Roadmap draws no shipped row whose key a live entry holds.
///
/// **Hard-wrapped goals are read in full** — a port of gsd-core 1.15.0's
/// `extractPhaseFieldMultiline` (`src/roadmap-parser.cts:2294`, #4731 / #4837).
/// Following lines are joined with single spaces, each trimmed, until the first
/// line that [`ends_field_continuation`]: a blank line, a `-` / `*` / `+` list
/// item (numbered items are NOT boundaries, as upstream), any `**Label**` line
/// of either case, a heading, a table row, or a code fence. A fence on the label
/// line itself means no goal, as upstream returns null. Two recorded
/// divergences:
///
/// * **C** — a `#####` / `######` heading ends the goal (upstream stops only at
///   `#{1,4}` and folds a deeper heading's text into the goal): here every
///   heading already ends the entry, one boundary for goals, the phase list and
///   sections.
/// * **D** — continuation always starts on the line AFTER the label line and
///   the same boundaries apply to it. Upstream's label regex crosses the newline
///   when the label line is empty, borrowing the next non-blank line even
///   across a blank line or when it is another field (`**Goal**:` then
///   `**Depends on**: Phase 1` reads as the goal upstream); here both yield no
///   goal, while an empty label line followed by plain prose still reads it.
///
/// **`Untrusted` values**: the text is the project's own prose and reaches a
/// cell only through `shown()`. Lines are joined with spaces, so no raw
/// newline from the roadmap reaches a cell.
pub fn parse_phase_goals(
    content: &str,
    mode: impl Into<ScanMode>,
) -> HashMap<String, crate::text::Untrusted> {
    static GOAL: OnceLock<Regex> = OnceLock::new();
    let mode = mode.into();
    let phase_heading = phase_heading_re(mode.convention);
    let goal = GOAL.get_or_init(|| {
        Regex::new(r"(?i)^[ \t]*\*\*Goal(?::\*\*|\*\*[ \t]*:?)[ \t]*(.*)$").unwrap()
    });
    let build_heading = build_heading_re();
    let any_heading = any_heading_re();

    // The goals of live entries, and those of entries in a shipped collapse.
    let mut goals: HashMap<String, crate::text::Untrusted> = HashMap::new();
    let mut shipped: HashMap<String, crate::text::Untrusted> = HashMap::new();
    let mut finalise = |pending: Option<((String, bool), Vec<String>)>| {
        let Some(((key, is_shipped), parts)) = pending else {
            return;
        };
        let text = parts.join(" ").trim().to_string();
        if !text.is_empty() {
            let map = if is_shipped { &mut shipped } else { &mut goals };
            map.entry(key)
                .or_insert_with(|| crate::text::Untrusted::from_untrusted_source(text));
        }
    };

    // (key, whether it lies in a shipped collapse) of the open entry.
    let mut open: Option<(String, bool)> = None;
    // (entry, parts) of a goal whose continuation lines are still being read.
    let mut pending: Option<((String, bool), Vec<String>)> = None;
    let mut live_build_keys: HashSet<String> = HashSet::new();
    let lines: Vec<&str> = content.lines().collect();
    let closed = closed_milestone_lines(&lines);
    let fenced = fenced_line_mask(&lines);
    let custom = mode.custom.then(|| CustomScan::new(&lines, &fenced));
    for (idx, line) in lines.iter().copied().enumerate() {
        if let Some(((_, is_shipped), parts)) = &mut pending {
            if *is_shipped == closed[idx] && !ends_field_continuation(line) {
                parts.push(line.trim().to_string());
                continue;
            }
            // The boundary line still goes through the loop below, so a
            // heading keeps opening / closing entries.
            finalise(pending.take());
        }
        // An entry ends at the edge of its region.
        if open
            .as_ref()
            .is_some_and(|(_, is_shipped)| *is_shipped != closed[idx])
        {
            open = None;
        }
        // A fenced example neither opens an entry nor supplies a goal
        // (gsd-core #5880).
        if fenced[idx] {
            continue;
        }
        if any_heading.is_match(line) {
            open = phase_heading
                .captures(line)
                .or_else(|| build_heading.captures(line))
                // Under bracket the key is the qualified identity the phase list
                // stores (`GSD.02-05`); a malformed bracket heading opens no
                // entry. `phase_key` leaves a qualified key as written.
                .and_then(|caps| bracket_number(mode.convention, line, &caps, 1))
                .map(|number| phase_key(number.trim_end_matches(['.', ','])))
                // Custom naming: a custom heading opens an entry too, keyed by
                // its declared id (`phase_key` leaves a custom id as written).
                .or_else(|| {
                    custom
                        .as_ref()
                        .and_then(|c| c.declared_id(line))
                        .map(|id| phase_key(&id))
                })
                .map(|key| (key, closed[idx]));
            if let Some((key, false)) = &open {
                if build_heading.is_match(line) {
                    live_build_keys.insert(key.clone());
                }
            }
            continue;
        }
        let Some(entry) = &open else {
            continue;
        };
        if let Some(caps) = goal.captures(line) {
            let first = caps[1].trim();
            // A fence on the label line: upstream returns null, so no goal.
            if !is_fence_line(first) {
                pending = Some((entry.clone(), vec![first.to_string()]));
            }
            // The first Goal line inside the entry wins, empty or not.
            open = None;
        }
    }
    finalise(pending.take());
    // The second parse is spent only on a roadmap that has shipped goals.
    if !shipped.is_empty() {
        let live: HashSet<String> = parse_roadmap_phases(content, mode)
            .iter()
            .map(|p| phase_key(&p.number))
            .chain(live_build_keys)
            .collect();
        for (key, text) in shipped {
            if !live.contains(&key) {
                goals.entry(key).or_insert(text);
            }
        }
    }
    goals
}

/// Whether `line` ends a multi-line field's continuation — gsd-core 1.15.0's
/// `extractPhaseFieldMultiline` boundary set, checked on the raw line: blank,
/// a `-` / `*` / `+` list item, a `**Label**` / `**Label:**` line of either
/// case, a heading ([`any_heading_re`], any level — divergence C), a table
/// row, or a code-fence opener.
fn ends_field_continuation(line: &str) -> bool {
    static LIST_ITEM: OnceLock<Regex> = OnceLock::new();
    static LABEL: OnceLock<Regex> = OnceLock::new();
    static TABLE_ROW: OnceLock<Regex> = OnceLock::new();
    static FENCE: OnceLock<Regex> = OnceLock::new();
    let list_item = LIST_ITEM.get_or_init(|| Regex::new(r"^\s*[-*+]\s").unwrap());
    let label =
        LABEL.get_or_init(|| Regex::new(r"^\s*\*\*[A-Za-z][A-Za-z ]*:?(?:\*\*)?:?\s").unwrap());
    let table_row = TABLE_ROW.get_or_init(|| Regex::new(r"^\s*\|").unwrap());
    let fence = FENCE.get_or_init(|| Regex::new(r"^\s*(?:`{3,}|~{3,})").unwrap());

    line.trim().is_empty()
        || list_item.is_match(line)
        || label.is_match(line)
        || any_heading_re().is_match(line)
        || table_row.is_match(line)
        || fence.is_match(line)
}

/// The full text of the roadmap entry for `phase_id` — its `Phase N:` heading
/// line and everything under it — or `None` when the roadmap has no such entry.
/// Display-only; the caller wraps the result as untrusted text.
///
/// **Why this exists (debug backlog-content-empty).** GSD's backlog capture
/// (`gsd-core/workflows/add-backlog.md`) writes an item's content ONLY here, as
/// `### Phase 999.N: … (BACKLOG)` under `## Backlog`, and gives its
/// `.planning/phases/999.N-<slug>/` directory nothing but a `.gitkeep`. So the
/// Backlog tab's content pane must read this section, not only the directory.
///
/// # Where the entry ends
///
/// At the first of, outside a fenced code block:
///
/// * a heading of the SAME or a HIGHER level than the entry's own (a deeper
///   `####` sub-heading inside a `###` entry is part of it), or
/// * a thematic break (`---`). Measured 2026-09-24 over every registered
///   project's ROADMAP.md: all six breaks inside a `Phase` entry sit directly
///   before the next entry or the document footer (`*Roadmap created: …*`),
///   none mid-body — so ending there keeps a footer out of the LAST entry
///   without truncating any real one.
///
/// Trailing blank lines are dropped. The id is matched by [`phase_key`], so
/// `999.1` never takes `999.10`'s entry and `0999.1` names `999.1`; the first
/// matching entry wins. The heading suffix is not inspected — a delivered item
/// reads `(PROMOTED AND DELIVERED)`, not `(BACKLOG)`, and is still its entry.
pub fn phase_section(content: &str, phase_id: &str) -> Option<String> {
    locate_phase_section(content, phase_id, None).map(|(_, text)| text)
}

/// [`phase_section`] for a bracket project: a bare token (`05`, `05.03`) also
/// finds the section of that phase in `active_milestone` (`GSD.02`, upper case,
/// [`super::phase_identity::IdentityContext::active_milestone`]); a qualified id
/// (`GSD.02-05`, `gsd.2-5`) finds its own as [`phase_section`] does. With `None`
/// this is exactly [`phase_section`].
pub fn phase_section_in(
    content: &str,
    phase_id: &str,
    active_milestone: Option<&str>,
) -> Option<String> {
    locate_phase_section(content, phase_id, active_milestone).map(|(_, text)| text)
}

/// The 1-based line of the heading [`phase_section`] would open on — the line
/// an editor jumps to when the Backlog tab's edit key opens ROADMAP.md
/// (quick-260924-drx). The SAME locator as [`phase_section`], so the line and
/// the displayed section cannot disagree about which entry is meant.
pub fn phase_section_line(content: &str, phase_id: &str) -> Option<usize> {
    locate_phase_section(content, phase_id, None).map(|(line, _)| line)
}

/// The title in the heading [`phase_section`] opens on, without `Phase N:` and an
/// optional tag before the separator. The SAME locator, so the title and the displayed
/// section cannot disagree about which entry is meant. A tag after the title
/// (`(BACKLOG)`) is part of it.
pub fn phase_section_title(content: &str, phase_id: &str) -> Option<String> {
    let (_, section) = locate_phase_section(content, phase_id, None)?;
    let heading = section.lines().next()?;
    // The grammars of the locator, in its order.
    [
        PhaseIdConvention::MilestonePrefixed,
        PhaseIdConvention::Bracket,
    ]
    .into_iter()
    .find_map(|convention| phase_heading_re(convention).captures(heading))
    .map(|caps| caps[2].to_string())
    .or_else(|| custom_heading(heading, false).map(|(_, title)| title))
}

/// `(1-based heading line, section text)` for [`phase_section`],
/// [`phase_section_line`] and [`phase_section_title`].
///
/// Headings are read with the milestone-prefixed id token under every
/// convention: upstream looks an already-known id up the same way
/// (`phaseMarkdownRegexSource` reads `M-NN` unconditionally). The wanted key
/// decides the match, so every legacy lookup is unchanged.
fn locate_phase_section(
    content: &str,
    phase_id: &str,
    active_milestone: Option<&str>,
) -> Option<(usize, String)> {
    let want = phase_key(phase_id);
    let want_custom = is_custom_shaped(&want);
    let want_fold = custom_fold(&want);
    // A qualified bracket id (`GSD.02-05`) is found through the bracket heading
    // grammar, folded (`gsd.02-5` finds `### [GSD.02] 05:`).
    // A bare token names a phase of the active milestone when one is given.
    let want_bracket = super::phase_identity::bracket_key(phase_id.trim()).or_else(|| {
        let active = active_milestone?;
        let id = phase_id.trim();
        let mut segments = id.split('.');
        let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (phase, sub) = (segments.next()?, segments.next());
        (segments.next().is_none() && numeric(phase) && sub.is_none_or(numeric))
            .then(|| super::phase_identity::bracket_key(&format!("{active}-{id}")))
            .flatten()
    });
    let lines: Vec<&str> = content.lines().collect();
    let fenced = fenced_line_mask(&lines);
    // (the entry's heading level, its 1-based heading line, its lines) once
    // the entry has opened.
    let mut section: Option<(usize, usize, Vec<&str>)> = None;
    for (idx, line) in lines.iter().copied().enumerate() {
        if !fenced[idx] {
            if let Some((level, _, _)) = &section {
                // A real ATX heading only: a `#` line indented by four spaces or
                // more is a comment in an indented code block.
                let ends_entry = thematic_break_re().is_match(line)
                    || atx_heading(line).is_some_and(|(own, _)| own <= *level);
                if ends_entry {
                    break;
                }
            } else if let Some(caps) =
                phase_heading_re(PhaseIdConvention::MilestonePrefixed).captures(line)
            {
                if phase_key(caps[1].trim_end_matches(['.', ','])) == want {
                    section = Some((heading_level(line), idx + 1, Vec::new()));
                }
            } else {
                if let Some(wanted) = want_bracket.as_deref() {
                    let found = phase_heading_re(PhaseIdConvention::Bracket)
                        .captures(line)
                        .and_then(|caps| bracket_number(PhaseIdConvention::Bracket, line, &caps, 1))
                        .and_then(|number| super::phase_identity::bracket_key(&number));
                    if found.as_deref() == Some(wanted) {
                        section = Some((heading_level(line), idx + 1, Vec::new()));
                    }
                }
                if section.is_none() && want_custom {
                    // A custom-shaped id is found through the custom heading
                    // grammar, folded (`auth` finds `### Phase AUTH:`). A numeric
                    // wanted id never reaches this branch.
                    if let Some((id, _)) = custom_heading(line, false) {
                        if custom_fold(&id) == want_fold {
                            section = Some((heading_level(line), idx + 1, Vec::new()));
                        }
                    }
                }
            }
        }
        if let Some((_, _, body)) = &mut section {
            body.push(line);
        }
    }
    let (_, heading_line, mut lines) = section?;
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    Some((heading_line, lines.join("\n")))
}

/// The phase a Progress table's Phase cell names.
#[derive(Debug, PartialEq, Eq)]
struct ProgressPhase {
    /// The id as written (`3`, `03`, `3.1`).
    id: String,
    /// The cell names the phase itself. A plan row (`3-01`) and a cell read only by its
    /// leading number (`3) C`) do not: they decide about a phase no other row names.
    names_itself: bool,
}

/// `stripPhaseCellDecoration`: a Phase cell without markdown. A link is its text (an empty
/// one a space), `**`, `__` and `~~` go, and so does a single `*` or `_` at the start, after
/// the id, or between a number and its name.
fn strip_phase_cell_decoration(cell: &str) -> String {
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^\]\[]*)\]\([^()]*\)").unwrap());
    static STAR_JOIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^((?i:Phase[ \t]+)?[0-9]+(?:[.-][0-9]+)*)\*([A-Za-z])").unwrap()
    });
    static AFTER_ID: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([0-9.:])[*_]+(\s|$)").unwrap());
    let text = LINK.replace_all(cell.trim(), |caps: &regex::Captures<'_>| {
        if caps[1].trim().is_empty() {
            " ".to_string()
        } else {
            caps[1].to_string()
        }
    });
    let text = text.replace("**", "").replace("__", "").replace("~~", "");
    let text = STAR_JOIN.replace(text.trim(), "$1 $2");
    let text = text.trim_start_matches(['*', '_']);
    AFTER_ID.replace_all(text, "$1$2").trim().to_string()
}

/// The phase id at the start of a Progress table's Phase cell (`parseProgressPhaseCell`,
/// gsd-core #6643): `3`, `3.`, `3:`, `Phase 3: C`, `**3.** C` and `[3. C](#p3)` are phase 3,
/// `2FA` and `01-setup` ids of their own. An id is matched whole, so `3.1` is not `3`; under
/// [`PhaseIdConvention::MilestonePrefixed`] it may carry one `-NN` part. Any other cell that
/// starts with a digit is read by that number, and `None` is a cell without an id (`AUTH`).
fn progress_phase_id(cell: &str, convention: PhaseIdConvention) -> Option<ProgressPhase> {
    static PATTERNS: [LazyLock<[Regex; 3]>; 2] = [
        LazyLock::new(|| phase_cell_patterns("")),
        LazyLock::new(|| phase_cell_patterns("(?:-[0-9]+)?")),
    ];
    static CUSTOM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?i:Phase[ \t]+)?([0-9][0-9A-Za-z_-]{0,62}[0-9A-Za-z_])[.:]?(?:\s|$)")
            .unwrap()
    });
    static PLAN_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\p{Pd}[0-9]").unwrap());
    let prefixed = convention == PhaseIdConvention::MilestonePrefixed;
    let [whole, token, leading] = &*PATTERNS[usize::from(prefixed)];
    let text = strip_phase_cell_decoration(cell);
    // The longest id of the convention, then a dash and a number: a plan of that phase.
    let is_plan_row = token
        .find(&text)
        .is_some_and(|id| PLAN_TAIL.is_match(&text[id.end()..]));
    let named = whole
        .captures(&text)
        .or_else(|| {
            CUSTOM
                .captures(&text)
                .filter(|caps| caps[1].bytes().any(|b| b.is_ascii_alphabetic()))
        })
        .map(|caps| caps[1].to_string());
    let names_itself = named.is_some() && !is_plan_row;
    named
        .or_else(|| leading.captures(&text).map(|caps| caps[1].to_string()))
        .map(|id| ProgressPhase { id, names_itself })
}

/// The patterns of [`progress_phase_id`] with `sub` after the leading digits: a whole id
/// ended by a separator or a space, an id at the start of the cell, a leading number.
fn phase_cell_patterns(sub: &str) -> [Regex; 3] {
    let id = format!(r"[0-9]+{sub}[A-Za-z]?(?:\.[0-9]+)*");
    [
        format!(r"^(?i:Phase[ \t]+)?({id})[.:]?(?:\s|$)"),
        format!(r"^(?i:Phase\s+)?{id}"),
        format!(r"^([0-9]+{sub}(?:\.[0-9]+)*)"),
    ]
    .map(|pattern| Regex::new(&pattern).unwrap())
}

/// Returns true when a `## Progress` table Phase cell is a backlog sentinel
/// (`Phase 0` / `Phase 999` / `999.x`) that must not be counted. The cell may
/// carry a label and markdown (`Phase 999: Ice`, `**999.** Ice`), so its id
/// ([`progress_phase_id`]) decides, or its first word where it has none. Bracket
/// cells are read by their own rule.
fn is_progress_sentinel(phase_cell: &str, convention: PhaseIdConvention) -> bool {
    // Under bracket a cell may lead with its `[CODE.MM]` tag (`[GSD.999] 01. Ice`,
    // the display form): the tag's milestone decides, as it does for a heading.
    if convention == PhaseIdConvention::Bracket {
        if let Some(rest) = phase_cell.trim_start().strip_prefix('[') {
            if let Some((tag, after)) = rest.split_once(']') {
                let number = after
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_end_matches('.');
                if let Some((code, milestone)) = tag.split_once('.') {
                    let key = super::phase_identity::qualified_key(
                        code,
                        milestone,
                        &super::phase_identity::canonical_pad(number),
                    );
                    if let Some(key) = key {
                        return super::phase_identity::is_bracket_sentinel(&key);
                    }
                    // A tag whose own phase is unreadable still names a milestone.
                    return super::phase_identity::is_bracket_sentinel(&format!(
                        "{code}.{milestone}-01"
                    ));
                }
            }
        }
    }
    if convention != PhaseIdConvention::Bracket {
        if let Some(ProgressPhase { id, .. }) = progress_phase_id(phase_cell, convention) {
            // An id that is no number (`999-ice`) is judged by its leading one.
            let digits = id.bytes().take_while(u8::is_ascii_digit).count();
            return is_sentinel_phase(&id)
                || (PhaseNum::parse(&id).is_none()
                    && matches!(id[..digits].parse::<u32>(), Ok(0 | 999)));
        }
    }
    let token = phase_cell
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_end_matches('.');
    is_sentinel_under(convention, token)
}

/// An ATX heading line as gsd-core's `tokenizeHeadings` reads it
/// (`src/markdown-sectionizer.cts`): up to 3 leading spaces, 1-6 `#`, then
/// end of line or a space/tab and the title. Returns `(level, title)`. The
/// title has its leading blanks, a closing `#` run (preceded by a blank) and
/// surrounding whitespace removed; a title made only of `#` is empty. A
/// trailing `\r` is ignored. Four leading spaces, or `#` glued to the title
/// (`##Progress`), make no heading.
pub(super) fn atx_heading(line: &str) -> Option<(usize, String)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    static CLOSING: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^ {0,3}(#{1,6})([ \t]+.*|[ \t]*)$").unwrap());
    let closing = CLOSING.get_or_init(|| Regex::new(r"[ \t]+#+[ \t]*$").unwrap());
    let line = line.strip_suffix('\r').unwrap_or(line);
    let caps = re.captures(line)?;
    let rest = caps[2].trim_start_matches([' ', '\t']);
    let rest = closing.replace(rest, "");
    let rest = if rest.trim_end_matches([' ', '\t']).chars().all(|c| c == '#') {
        ""
    } else {
        &rest
    };
    Some((caps[1].len(), rest.trim().to_string()))
}

/// Per line: whether it is a code-fence delimiter or sits inside a fenced code
/// block. A port of the fence state machine in gsd-core's
/// `src/markdown-sectionizer.cts` (`stripFencedCode` / `tokenizeHeadings`):
/// - a delimiter is up to 3 spaces, then 3+ backticks or tildes, then anything;
/// - with no fence open, a backtick run whose trailing text holds a backtick is
///   an ordinary line (CommonMark 4.5); any other delimiter opens a fence;
/// - inside a fence, a delimiter of the same character, at least as long and
///   followed by only whitespace, closes it; every other line is content;
/// - an unterminated fence runs to the end of the input.
///
/// Every reader of this file that skips fenced code asks this one mask, and so does the
/// title of a backlog item's `.md` file.
pub(crate) fn fenced_line_mask(lines: &[&str]) -> Vec<bool> {
    let mut open: Option<FenceDelimiter<'_>> = None;
    lines
        .iter()
        .map(|line| {
            let Some(delimiter) = FenceDelimiter::of(line) else {
                return open.is_some();
            };
            match &open {
                None if !delimiter.can_open() => return false,
                None => open = Some(delimiter),
                Some(opener) if delimiter.closes(opener) => open = None,
                Some(_) => {}
            }
            true
        })
        .collect()
}

/// The first and last line of every code block that is closed again, by the rules of
/// [`fenced_line_mask`].
pub(super) fn closed_fences(lines: &[&str]) -> Vec<(usize, usize)> {
    let mut blocks = Vec::new();
    let mut open: Option<(usize, FenceDelimiter<'_>)> = None;
    for (at, line) in lines.iter().enumerate() {
        let Some(delimiter) = FenceDelimiter::of(line) else {
            continue;
        };
        match &open {
            None if delimiter.can_open() => open = Some((at, delimiter)),
            Some((from, opener)) if delimiter.closes(opener) => {
                blocks.push((*from, at));
                open = None;
            }
            _ => {}
        }
    }
    blocks
}

/// A line that is a code-fence delimiter by its shape (see [`fenced_line_mask`]).
struct FenceDelimiter<'a> {
    mark: char,
    length: usize,
    tail: &'a str,
}

impl<'a> FenceDelimiter<'a> {
    fn of(raw: &'a str) -> Option<Self> {
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"^ {0,3}(`{3,}|~{3,})(.*)$").unwrap());
        let caps = re.captures(raw.strip_suffix('\r').unwrap_or(raw))?;
        let (run, tail) = (caps.get(1)?.as_str(), caps.get(2)?.as_str());
        Some(FenceDelimiter {
            mark: run.chars().next()?,
            length: run.len(),
            tail,
        })
    }

    fn can_open(&self) -> bool {
        self.mark != '`' || !self.tail.contains('`')
    }

    fn closes(&self, opener: &FenceDelimiter<'_>) -> bool {
        self.mark == opener.mark && self.length >= opener.length && self.tail.trim().is_empty()
    }
}

/// Per line: whether it is inside an HTML comment (`hiddenLineStarts`, gsd-core #7265). A
/// comment opens on a line whose first text is `<!--`, so one quoted in prose or in a
/// closed code fence opens nothing. A stray opener must not hide what follows: a comment
/// that is never closed covers its own line, and a fence that is never closed ends the
/// pass.
fn html_comment_mask(lines: &[&str]) -> Vec<bool> {
    let mut hidden = vec![false; lines.len()];
    let last_end = lines.iter().rposition(|line| line.contains("-->"));
    let mut in_comment = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if in_comment || line.trim().starts_with("<!--") {
            hidden[i] = true;
            let mut rest = line;
            while let Some(at) = rest.find(if in_comment { "-->" } else { "<!--" }) {
                rest = &rest[at + if in_comment { 3 } else { 4 }..];
                in_comment = !in_comment;
            }
            in_comment &= last_end.is_some_and(|end| i < end);
        } else if let Some(opener) = FenceDelimiter::of(line).filter(FenceDelimiter::can_open) {
            let close = (i + 1..lines.len())
                .find(|&at| FenceDelimiter::of(lines[at]).is_some_and(|d| d.closes(&opener)));
            match close {
                Some(at) => i = at,
                None => break,
            }
        }
        i += 1;
    }
    hidden
}

/// gsd-core's `isProgressHeadingTitle` (`src/roadmap-progress.cts`): the title
/// starts with the word `Progress`, any suffix admitted (`Progress`, `Progress
/// Tracker`, `Progress (v2.1)`), case-insensitive. `Progression` is not one.
fn is_progress_heading_title(title: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^Progress\b").unwrap())
        .is_match(title.trim())
}

/// The milestone token gsd-core compares by identity, not spelling (#5165,
/// `normalizeMilestoneToken` in `src/roadmap-progress.cts`): `v1.1`, `V1.1`,
/// ` 1.1 `, `**v1.1**`, a backticked `v1.1`, `v1.1 (current)` and
/// `[v1.1](ROADMAP.md#v11)` all name `1.1`, and `v1.10` stays `1.10`.
///
/// A markdown link is replaced by its text; the first whitespace-separated
/// token is kept; a leading run of `*`, `_`, backtick and a trailing run of
/// `*`, `_`, backtick, `:`, `,`, `;` are stripped; then one leading `v`/`V` is
/// dropped and the rest ASCII-lowercased. Blank input gives an empty string.
///
/// Deliberately not built on [`same_milestone`] / `split_milestone_label`:
/// those need a `v`/`M` short id and so would not match `1.1` to `v1.1`.
/// [`label_names_milestone`] combines the two for STATE.md's `milestone:`.
fn normalize_milestone_token(value: &str) -> String {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let link = LINK.get_or_init(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
    let unlinked = link.replace_all(value.trim(), "$1");
    let first = unlinked.split_whitespace().next().unwrap_or("");
    let first = first
        .trim_start_matches(['*', '_', '`'])
        .trim_end_matches(['*', '_', '`', ':', ',', ';']);
    let first = first.strip_prefix(['v', 'V']).unwrap_or(first);
    first.to_ascii_lowercase()
}

/// Parse the authoritative Progress table from ROADMAP.md content, for the
/// current milestone.
///
/// **Which table (gsd-core #5761, `src/roadmap-progress.cts`).** A Progress section
/// is a level-2 ATX heading outside fenced code and HTML comments whose title
/// starts with the word `Progress` (`## Progress`, `## Progress Tracker`,
/// `## Progress (v2.1)`; not `## Progression`, `### Progress`, `# Progress`, or a
/// 4-space-indented heading), ending at the next level-1/2 heading outside fenced
/// code. Of several, [`current_progress_section`] takes the current milestone's. The
/// table is the first one in that section whose header holds `Phase` and `Plans
/// Complete`; a table without them (a milestone summary table, say) is skipped.
/// A section with no such table gives `None` and never falls through to a later
/// table (#2012). A document with no Progress heading also gives `None`: upstream
/// scans the whole document there, but this app's only caller then keeps the
/// STATE.md counts GSD itself writes, and a whole-document scan would reopen the
/// decoy risk (inferred, I-1).
///
/// Columns are matched by NAME (case-insensitive), not position, so both the
/// flat 4-column layout (`Phase | Plans Complete | Status | Completed`) and the
/// milestone-grouped 5-column layout (with an extra `Milestone` column) — as
/// well as any column reordering — are handled. Returns `None` when the
/// `## Progress` section is absent or its table header cannot be interpreted
/// (missing the required `Phase` / `Plans Complete` columns).
///
/// **Milestone slice (gsd-core #5165, `src/roadmap-progress.cts`).** The wanted
/// milestone is `state_milestone` (STATE.md `milestone:`, the caller's source),
/// else the ROADMAP's own in-progress milestone ([`active_milestone`]). When one
/// resolves and the table has a `Milestone` column, only rows whose Milestone
/// cell names it (compared by [`normalize_milestone_token`]) are counted, so a
/// roadmap that keeps v1, v2 and v3 rows in one table reports the current
/// milestone's counts alone. Two rules, each an audit-tagged inference:
/// - no resolvable milestone, or no `Milestone` column: every row counts
///   (upstream: an absent milestone keeps every row);
/// - a resolved milestone the table has no row for: `None`, so the caller keeps
///   the STATE.md counts rather than a foreign milestone's (upstream's
///   `deriveProgressFromRoadmap` yields nulls for the same case).
///
/// **Phases, not rows (gsd-core #7455).** Rows whose cells name one phase
/// ([`progress_phase_id`], so `3` and `03`) count once, and the phase is complete
/// when every row that names it is; plan rows (`3-01`) decide only about a phase
/// without a row of its own. A cell without an id counts as a phase of its own. The
/// plan totals are the sum over all counted rows.
///
/// Pure: takes `&str`, returns `Option<RoadmapProgress>`, mutates nothing.
///
/// mod.rs prefers this over STATE.md frontmatter when present.
pub fn roadmap_progress(content: &str, state_milestone: &str) -> Option<RoadmapProgress> {
    roadmap_progress_in(content, state_milestone, PhaseIdConvention::Legacy)
}

/// Whether a Progress-table Status cell counts the phase as complete.
///
/// gsd-core #6170 (`phase-status.cts`, `CELL_TOKEN_RE`): the cell's LEADING
/// token is `Complete` or `Completed` (ASCII case-insensitive) followed by the
/// end of the cell or a non-word character (the regex's `(?!\w)`; the `regex`
/// crate has no lookahead, so this is a prefix check). Prose after the token is
/// ignored (#4925), because `phase complete` now writes `Complete - <prose>` and
/// leaves `Completed` cells as they are. `Completeness review`, `Complete_x`,
/// `Not started`, `In Progress` and a glyph-led `✅ Complete` do not count. An
/// exact `Done` also counts: gsdmm's own long-standing extra, kept.
fn is_complete_status_cell(cell: &str) -> bool {
    let cell = cell.trim();
    if cell.eq_ignore_ascii_case("done") {
        return true;
    }
    let bytes = cell.as_bytes();
    if bytes.len() < "complete".len()
        || !bytes[.."complete".len()].eq_ignore_ascii_case(b"complete")
    {
        return false;
    }
    let mut rest = &cell["complete".len()..];
    if rest
        .as_bytes()
        .first()
        .is_some_and(|b| b.eq_ignore_ascii_case(&b'd'))
    {
        rest = &rest[1..];
    }
    rest.chars()
        .next()
        .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
}

/// [`roadmap_progress`] under `convention`: the sentinel rows the table leaves
/// out are the convention's own ([`is_sentinel_under`]), so under
/// [`PhaseIdConvention::Bracket`] a `[GSD.999]`-tagged or `999` row is not
/// counted and a bare `0` row is (D-06). Every other convention reads exactly
/// what [`roadmap_progress`] reads.
pub fn roadmap_progress_in(
    content: &str,
    state_milestone: &str,
    convention: PhaseIdConvention,
) -> Option<RoadmapProgress> {
    let lines: Vec<&str> = content.lines().collect();
    // #5165: the wanted milestone, STATE.md's first, else the roadmap's own.
    let wanted = if normalize_milestone_token(state_milestone).is_empty() {
        active_milestone(content).unwrap_or_default()
    } else {
        state_milestone.to_string()
    };
    let want = normalize_milestone_token(&wanted);
    let section = current_progress_section(content, &lines, &wanted, convention)?;
    let scope = &lines[section];
    let ProgressTable {
        header_idx,
        columns,
        phase_col,
        plans_col,
        status_col,
        milestone_col,
    } = progress_table(scope)?;
    let slice = milestone_col.filter(|_| !want.is_empty());

    static PLANS: OnceLock<Regex> = OnceLock::new();
    let plans_re = PLANS.get_or_init(|| Regex::new(r"(\d+)\s*/\s*(\d+)").unwrap());

    let mut progress = RoadmapProgress::default();
    let mut matched_milestone = false;
    // Per phase, whether its rows are complete: the ones that name it, then the others.
    let mut phases: BTreeMap<(String, String), [Vec<bool>; 2]> = BTreeMap::new();

    for l in scope.iter().skip(header_idx + 2) {
        if !is_table_row(l) {
            break; // table ended
        }
        let cells = split_table_row(l);
        if cells.len() < columns {
            continue;
        }
        if let Some(mc) = slice {
            let cell = cells.get(mc).map(String::as_str).unwrap_or("");
            if normalize_milestone_token(cell) != want {
                continue;
            }
            matched_milestone = true;
        }
        let phase_cell = cells
            .get(phase_col)
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        if phase_cell.is_empty() || is_progress_sentinel(phase_cell, convention) {
            continue;
        }
        let complete = status_col
            .and_then(|sc| cells.get(sc))
            .is_some_and(|status| is_complete_status_cell(status));
        // Bracket ids are qualified by their own tag and are counted row by row.
        let phase = (convention != PhaseIdConvention::Bracket)
            .then(|| progress_phase_id(phase_cell, convention))
            .flatten();
        match phase {
            Some(phase) => {
                // Without a slice the rows of several milestones stand side by side, and
                // each milestone has its own phase 1.
                let milestone = milestone_col
                    .filter(|_| slice.is_none())
                    .and_then(|column| cells.get(column))
                    .map(|cell| normalize_milestone_token(cell))
                    .unwrap_or_default();
                let key = phase_key(&phase.id).to_ascii_lowercase();
                phases.entry((milestone, key)).or_default()[usize::from(!phase.names_itself)]
                    .push(complete);
            }
            None => {
                progress.total_phases += 1;
                progress.completed_phases += u32::from(complete);
            }
        }

        if let Some(cell) = cells.get(plans_col) {
            if let Some(m) = plans_re.captures(cell.trim()) {
                progress.completed_plans += m[1].parse::<u32>().unwrap_or(0);
                progress.total_plans += m[2].parse::<u32>().unwrap_or(0);
            }
        }
    }

    if slice.is_some() && !matched_milestone {
        return None;
    }
    for [own, others] in phases.values() {
        let judges = if own.is_empty() { others } else { own };
        progress.total_phases += 1;
        progress.completed_phases += u32::from(judges.iter().all(|complete| *complete));
    }
    Some(progress)
}

/// The line ranges below each Progress heading: level 2, titled `Progress…`, outside
/// fenced code and HTML comments, up to the next level-1/2 heading outside fenced code.
fn progress_sections(lines: &[&str]) -> Vec<Range<usize>> {
    let fenced = fenced_line_mask(lines);
    let commented = html_comment_mask(lines);
    let heading_at = |i: usize| -> Option<(usize, String)> {
        if fenced[i] {
            None
        } else {
            atx_heading(lines[i])
        }
    };
    let bounds: Vec<(usize, bool)> = (0..lines.len())
        .filter_map(|i| {
            let (level, title) = heading_at(i).filter(|(level, _)| *level <= 2)?;
            let progress = level == 2 && !commented[i] && is_progress_heading_title(&title);
            Some((i, progress))
        })
        .collect();
    bounds
        .iter()
        .enumerate()
        .filter(|(_, (_, progress))| *progress)
        .map(|(n, (start, _))| start + 1..bounds.get(n + 1).map_or(lines.len(), |next| next.0))
        .collect()
}

/// The Progress section that counts for the milestone `wanted` names (gsd-core #6920,
/// #6643): the first one in that milestone's part of the roadmap when it holds a table,
/// else the first whose table has a row of that milestone, else the first of all. The
/// milestone's part runs from a heading that names it to the next one that names another
/// ([`scan_milestones`]). The last fallback is gsdmm's own [inferred]: upstream counts
/// nothing there, while this app would then show the STATE.md counts of the same table.
fn current_progress_section(
    content: &str,
    lines: &[&str],
    wanted: &str,
    convention: PhaseIdConvention,
) -> Option<Range<usize>> {
    let sections = progress_sections(lines);
    let want = normalize_milestone_token(wanted);
    if sections.len() < 2 || want.is_empty() {
        return sections.into_iter().next();
    }
    let (milestones, headings) = scan_milestones(content, convention, wanted);
    let in_part = |section: &Range<usize>| {
        headings
            .iter()
            .rev()
            .find(|(line, _)| *line < section.start)
            .and_then(|(_, at)| milestones.get(*at))
            .is_some_and(|m| label_names_milestone(m.label.as_raw_for_logic_only(), wanted))
    };
    let names_it = |section: &Range<usize>| {
        let scope = &lines[section.clone()];
        let Some(table) = progress_table(scope) else {
            return false;
        };
        let Some(column) = table.milestone_col else {
            return false;
        };
        scope
            .iter()
            .skip(table.header_idx + 2)
            .take_while(|line| is_table_row(line))
            .any(|line| {
                split_table_row(line)
                    .get(column)
                    .is_some_and(|cell| normalize_milestone_token(cell) == want)
            })
    };
    let chosen = sections
        .iter()
        .find(|section| in_part(section))
        .filter(|section| progress_table(&lines[(*section).clone()]).is_some())
        .or_else(|| sections.iter().find(|section| names_it(section)))
        .or_else(|| sections.first());
    chosen.cloned()
}

fn is_table_row(line: &str) -> bool {
    line.trim().starts_with('|')
}

/// Where a section's Progress table starts and what its columns are.
struct ProgressTable {
    /// The header's line in the section; the delimiter row follows it.
    header_idx: usize,
    columns: usize,
    phase_col: usize,
    plans_col: usize,
    status_col: Option<usize>,
    milestone_col: Option<usize>,
}

/// The first table of the section `scope` whose header holds both `Phase` and `Plans
/// Complete` (case-insensitive, I-5). A table without them is skipped; a section with none
/// yields `None` and never reaches past its own end (#2012 decoy avoidance). The probe
/// reads the section's lines as they are, fenced ones included (I-6), as upstream
/// `findTableWithColumns` does.
fn progress_table(scope: &[&str]) -> Option<ProgressTable> {
    let is_delimiter = |line: &str| {
        let t = line.trim();
        t.starts_with('|')
            && t.contains('-')
            && t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t'))
    };
    (1..scope.len()).find_map(|next| {
        // A header row is a `|`-delimited line immediately followed by a delimiter row.
        let header_idx = next - 1;
        if !is_table_row(scope[header_idx]) || !is_delimiter(scope[next]) {
            return None;
        }
        let headers = split_table_row(scope[header_idx]);
        let col = |name: &str| headers.iter().position(|h| h.eq_ignore_ascii_case(name));
        Some(ProgressTable {
            header_idx,
            columns: headers.len(),
            phase_col: col("Phase")?,
            plans_col: col("Plans Complete")?,
            status_col: col("Status"),
            milestone_col: col("Milestone"),
        })
    })
}

// Compiled once, like every pattern of this file: compiling the milestone patterns
// per call was two thirds of the whole project parse (quick 261222-ih3).
static MILESTONES_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^##[ \t]+Milestones\b").unwrap());
static MILESTONES_BOUNDARY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#{1,2}[ \t]").unwrap());
static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());

/// The in-progress milestone named in ROADMAP.md's `## Milestones` list.
///
/// GSD writes that list as `- 🚧 **<name>** - Phases 1-7 (in progress)`, with
/// `✅` / `📋` for shipped and planned ones. The bold text of the first entry
/// marked `🚧` or `(in progress)` is returned; `None` when the section is
/// absent or nothing in it is marked in progress.
///
/// The fallback for a STATE.md without a `milestone:` key — a project whose
/// roadmap names its milestone should not render an empty `Milestone:` field.
pub fn active_milestone(content: &str) -> Option<String> {
    let mut in_section = false;
    for line in content.lines() {
        if MILESTONES_HEADING.is_match(line) {
            in_section = true;
            continue;
        }
        if !in_section {
            continue;
        }
        if MILESTONES_BOUNDARY.is_match(line) {
            break;
        }
        let t = line.trim_start();
        if !(t.starts_with("- ") || t.starts_with("* ")) {
            continue;
        }
        if line.contains('\u{1F6A7}') || line.to_ascii_lowercase().contains("(in progress)") {
            if let Some(caps) = BOLD.captures(line) {
                let name = caps[1].trim();
                if !name.is_empty() {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

/// One milestone a ROADMAP.md names, with the phases it covers (quick
/// 260923-md1). Display-only: the Roadmap graph's header band and row-end
/// labels read it; no gate or action does.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadmapMilestone {
    /// The label as written, e.g. `v2.0 Autonomous Orchestration`.
    ///
    /// **`Untrusted`, not `String`**: it is third-party text out of the
    /// project's ROADMAP.md, so it reaches a cell only through `shown()`, and
    /// `ProjectState` gains no free-string field.
    pub label: crate::text::Untrusted,
    /// Inclusive declared range (`Phases A-B`), when numeric.
    pub first: Option<PhaseNum>,
    pub last: Option<PhaseNum>,
    /// `phase_key`s of phases nested under the milestone's heading. Generated
    /// by the reader for logic only; never rendered.
    pub scoped_phases: Vec<String>,
    /// A `🚧` or `in progress` marker was seen on one of its lines.
    pub in_progress: bool,
}

impl RoadmapMilestone {
    /// Whether `phase_id` lies within the declared inclusive range exactly,
    /// without the inserted-decimal extension `range_contains` adds.
    fn strict_range_contains(&self, phase_id: &str) -> bool {
        match (&self.first, &self.last, PhaseNum::parse(phase_id)) {
            (Some(first), Some(last), Some(p)) => *first <= p && p <= *last,
            _ => false,
        }
    }

    /// Whether the declared range covers `phase_id`. Numeric, and an inserted
    /// decimal belongs to its integer's milestone: `Phases 1-7` holds `7.1`.
    fn range_contains(&self, phase_id: &str) -> bool {
        match (&self.first, &self.last, PhaseNum::parse(phase_id)) {
            (Some(first), Some(last), Some(p)) => {
                *first <= p && (p <= *last || p.major() == last.major())
            }
            _ => false,
        }
    }

    /// Whether the roadmap says which phases this milestone has: a numeric range or at
    /// least one phase under its heading.
    pub(super) fn declares_phases(&self) -> bool {
        (self.first.is_some() && self.last.is_some()) || !self.scoped_phases.is_empty()
    }

    /// Whether this milestone holds `phase_id`, by range or heading scope.
    pub fn contains(&self, phase_id: &str) -> bool {
        self.range_contains(phase_id) || self.scoped_phases.contains(&phase_key(phase_id))
    }
}

/// The index of the milestone holding `phase_id`: the first whose declared
/// range covers it exactly, else the first whose range covers it through the
/// inserted-decimal rule, else the first whose heading scope does.
///
/// The exact pass comes first so an overlap resolves to the declared range:
/// with `Phases 1-7` and `Phases 7.1-12`, `7.1` belongs to the second.
pub fn milestone_index_of(ms: &[RoadmapMilestone], phase_id: &str) -> Option<usize> {
    ms.iter()
        .position(|m| m.strict_range_contains(phase_id))
        .or_else(|| ms.iter().position(|m| m.range_contains(phase_id)))
        .or_else(|| {
            let key = phase_key(phase_id);
            ms.iter().position(|m| m.scoped_phases.contains(&key))
        })
}

/// The index of the milestone a LIVE phase (one the roadmap still lists outside
/// its shipped collapses) belongs to, with `active` the active milestone.
///
/// A live phase needs its own lookup because GSD's `--reset-phase-numbers`
/// gives milestones overlapping ranges, and the shipped one is listed first:
/// [`milestone_index_of`] would put the open phase 1 of `v2.0 Phases 1-3` into
/// `v1.0 Phases 1-4`. So the active milestone is asked first, then the active
/// and the later ones (roadmaps list in order), then all of them.
///
/// The active milestone is asked for its exact range or its heading scope, not
/// with [`RoadmapMilestone::contains`]: the inserted-decimal rule there would
/// take phase 7.1 from a following milestone that declares `Phases 7.1-12`.
pub(crate) fn live_milestone_index_of(
    ms: &[RoadmapMilestone],
    active: Option<usize>,
    phase_id: &str,
) -> Option<usize> {
    let from_active = active.and_then(|at| {
        let own = ms.get(at)?;
        if own.strict_range_contains(phase_id) || own.scoped_phases.contains(&phase_key(phase_id)) {
            return Some(at);
        }
        milestone_index_of(&ms[at..], phase_id).map(|i| at + i)
    });
    from_active.or_else(|| milestone_index_of(ms, phase_id))
}

/// Whether the milestone labelled `label` is the one STATE.md's `milestone:`
/// value `wanted` names: by the rule that merges two labels of one milestone
/// ([`same_milestone`]), or, for a value of one word, by the label's first token
/// ([`normalize_milestone_token`], so `v2.0`, `2.0` and `v2.0:` are one).
///
/// A value of several words is never compared by its first token: that token of
/// `Milestone 2: B` is `Milestone`, which `Milestone 1: A` shares.
pub(super) fn label_names_milestone(label: &str, wanted: &str) -> bool {
    if same_milestone(label, wanted) {
        return true;
    }
    let token = normalize_milestone_token(wanted);
    wanted.split_whitespace().nth(1).is_none()
        && !token.is_empty()
        && normalize_milestone_token(label) == token
}

/// The active milestone: the one STATE.md names (its label, or a short form such
/// as `v2.0` or `Milestone 2`, see [`label_names_milestone`]), else the first
/// in-progress one, else `None`.
pub fn active_milestone_index(ms: &[RoadmapMilestone], state_milestone: &str) -> Option<usize> {
    let wanted = state_milestone.trim();
    if !wanted.is_empty() {
        let hit = ms
            .iter()
            .position(|m| label_names_milestone(m.label.as_raw_for_logic_only(), wanted));
        if hit.is_some() {
            return hit;
        }
    }
    ms.iter().position(|m| m.in_progress)
}

/// Split a milestone label into a short id and a name: `Milestone 1: Foo` →
/// (`M1`, `Foo`), `v7.0 — Foundation` → (`v7.0`, `Foundation`). Punctuation
/// that ends the short id (`v7.0: Foundation`) belongs to neither. Pure text:
/// the reader uses it on raw text for logic, the graph on ESCAPED text.
pub fn split_milestone_label(label: &str) -> (String, String) {
    static NUMBERED: OnceLock<Regex> = OnceLock::new();
    let numbered = NUMBERED.get_or_init(|| Regex::new(r"(?i)^Milestone\s+(\d+)").unwrap());
    let t = label.trim();
    let short_id = |token: &str| token.trim_end_matches([':', ',', ';']).to_string();
    let (short, rest) = match numbered.captures(t) {
        Some(caps) => {
            let end = caps.get(0).map_or(0, |m| m.end());
            (format!("M{}", &caps[1]), &t[end..])
        }
        None => match t.split_once(char::is_whitespace) {
            Some((head, tail)) => (short_id(head), tail),
            None => (short_id(t), ""),
        },
    };
    let rest = rest
        .trim()
        .trim_start_matches([':', '-', '\u{2013}', '\u{2014}'])
        .trim();
    let unquoted = [('"', '"'), ('\u{201C}', '\u{201D}')]
        .iter()
        .find_map(|&(open, close)| rest.strip_prefix(open).and_then(|r| r.strip_suffix(close)))
        .unwrap_or(rest);
    (short, unquoted.to_string())
}

/// The numeric segments of a `v`-prefixed version token (`v0.11` → `[0, 11]`),
/// or `None` when `token` is not one.
fn version_segments(token: &str) -> Option<Vec<u64>> {
    let rest = token.strip_prefix(['v', 'V'])?;
    let segments = rest
        .split('.')
        .map(|seg| {
            if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
                seg.parse::<u64>().ok()
            } else {
                None
            }
        })
        .collect::<Option<Vec<u64>>>()?;
    (!segments.is_empty()).then_some(segments)
}

/// Whether version `a` is strictly lower than `b`, segment by segment with a
/// missing segment read as 0 (`v1` == `v1.0`, `v0.9 < v0.11 < v0.12`).
fn version_lower(a: &[u64], b: &[u64]) -> bool {
    let len = a.len().max(b.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..len)
        .map(|i| at(a, i).cmp(&at(b, i)))
        .find(|o| o.is_ne())
        .is_some_and(|o| o.is_lt())
}

/// Which milestones are shipped, one flag per milestone — the input to the
/// Roadmap's collapsed shipped-milestones row (D-A07). Display-only.
///
/// A milestone qualifies only when it declares phases
/// ([`RoadmapMilestone::declares_phases`]). A heading that only mentions a version, like a coverage
/// section that ends `(v1.5)`, opens no milestone at all (gsd-core #6149), and
/// a stray milestone without either is never shipped. Then:
///
/// 1. When [`active_milestone_index`] finds the active milestone at `a`, every
///    qualifying milestone listed before it is shipped (roadmaps list in order).
/// 2. Otherwise, when STATE.md's milestone starts with a version token
///    (`v0.12`), a qualifying milestone whose short id is a version compared
///    LOWER by numeric segments is shipped — never lexicographically, so
///    `v0.9 < v0.11 < v0.12` (sentriq: no roadmap milestone is `v0.12`).
/// 3. Otherwise nothing is.
pub fn shipped_milestones(ms: &[RoadmapMilestone], state_milestone: &str) -> Vec<bool> {
    if let Some(active) = active_milestone_index(ms, state_milestone) {
        return ms
            .iter()
            .enumerate()
            .map(|(i, m)| i < active && m.declares_phases())
            .collect();
    }
    let Some(current) = state_milestone
        .split_whitespace()
        .next()
        .and_then(version_segments)
    else {
        return vec![false; ms.len()];
    };
    ms.iter()
        .map(|m| {
            let (short, _) = split_milestone_label(m.label.as_raw_for_logic_only());
            m.declares_phases()
                && version_segments(&short).is_some_and(|own| version_lower(&own, &current))
        })
        .collect()
}

/// How many phases a milestone declares: with a numeric range, the count of
/// integer majors `last.major() - first.major() + 1` (`Phases 1-7.1` → 7);
/// else the number of scoped phases; else 0.
///
/// A display-only approximation: inserted decimal phases (`7.1`) are not
/// counted on top of their integer, because a range cannot say how many were
/// inserted.
pub fn declared_phase_count(m: &RoadmapMilestone) -> u32 {
    match (&m.first, &m.last) {
        (Some(first), Some(last)) if last.major() >= first.major() => {
            last.major() - first.major() + 1
        }
        _ => u32::try_from(m.scoped_phases.len()).unwrap_or(u32::MAX),
    }
}

/// A short id two spellings of one milestone share: `v2.0`, `M3`.
fn is_version_like(short: &str) -> bool {
    let mut chars = short.chars();
    match chars.next() {
        Some('v' | 'V') => chars.next().is_some_and(|c| c.is_ascii_digit()),
        Some('M' | 'm') => {
            let rest: Vec<char> = chars.collect();
            !rest.is_empty() && rest.iter().all(char::is_ascii_digit)
        }
        _ => false,
    }
}

/// Whether two raw labels name the same milestone (PI-7).
fn same_milestone(a: &str, b: &str) -> bool {
    if a.trim().eq_ignore_ascii_case(b.trim()) {
        return true;
    }
    let (sa, _) = split_milestone_label(a);
    let (sb, _) = split_milestone_label(b);
    is_version_like(&sa) && is_version_like(&sb) && sa.eq_ignore_ascii_case(&sb)
}

/// Every milestone a ROADMAP.md names, in roadmap order, deduped. Never fails;
/// empty when nothing matches.
///
/// Sources (research §1): `## Milestones` bullets (label = the bold text),
/// `<summary>` lines, and `##`-`####` headings that carry a version token or
/// `Milestone <n>`. Each may declare `Phases A-B`; a `## Milestones` bullet
/// may also declare a single `Phase N`. A milestone heading additionally
/// opens a scope that collects the phase headers nested beneath it, closed by
/// the next heading of the same or a higher level.
///
/// Under [`PhaseIdConvention::MilestonePrefixed`] the heading scope reads
/// `M-NN` phase headings and checklist entries (`### Phase 3-01: Migrate to v2
/// API` is a phase, never a `v2` milestone; upstream 30322c042
/// `buildCurrentMilestoneRoadmapPhaseIdsField`). The milestone-list `range` /
/// `single` regexes and the [`extract_phase_id`] endpoints keep the legacy
/// token, because there is no `M-NN` milestone-list range grammar to port
/// (quick-261105-fq6, musk M-0043 item 3 — not applicable):
/// - gsd-core 1.20.1 has no milestone-list range reader. No `phases?\s+<id>`
///   range reader exists in `src/roadmap-parser.cts`, `src/milestone.cts`,
///   `src/roadmap.cts` or `src/init.cts`; the only `\bphases?\s+(` source is
///   `PHASE_DEP_REF_SOURCE`, used for dependency lists only (`init.cts:3378`,
///   `planning-inspect.cts:1071`). Current-milestone membership is heading
///   scope, which this function reads under M-NN.
/// - Its M-NN migrator (`src/roadmap-upgrade.cts`) never rewrites milestone
///   bullets: it contains no `Phases` rewrite.
/// - Its template (`templates/roadmap.md:145-152`) shows only legacy
///   `Phases 1-4` bullets.
pub fn roadmap_milestones(content: &str, mode: impl Into<ScanMode>) -> Vec<RoadmapMilestone> {
    roadmap_milestones_in(content, mode, "")
}

/// [`roadmap_milestones`] with STATE.md's `milestone:` (`state_milestone`).
///
/// Only a bracket project reads it (D-08). Under [`PhaseIdConvention::Bracket`] a
/// heading of level 2-3 that is a bracket followed by a **name**
/// (`## [GSD.02] Foundation`, never a phase heading such as `### [GSD.02] 05:`)
/// opens a milestone of its own, and its section runs to the next bracket
/// milestone heading of another id ([`isBracketMilestoneBoundary`],
/// `src/roadmap-parser.cts:502-514`, v1.24.0): a heading of the **same** id
/// (`## [GSD.02] Foundation (Phase Details)`) continues it, and a bracket phase
/// heading never ends it, at any level. Its scope is the qualified keys (and
/// migration-window numeric ids) of the phases nested in it, so
/// [`milestone_index_of`] tells `GSD.01-05` from `GSD.02-05`.
///
/// When no milestone is labelled by `state_milestone` (no `vX.Y` heading names
/// it), the first name-only bracket milestone whose `MM` is STATE's major, padded
/// to two digits, is the active one: port of `bracketFallbackHeadingMatches`
/// (`src/roadmap-parser.cts:1450-1477`, v1.24.0). It is labelled
/// `{STATE's first token} {its name}` (`v2.0 Foundation`) so STATE.md's
/// `milestone: v2.0` finds it through [`active_milestone_index`] [inferred]: the
/// label is the one handle that function matches on.
pub fn roadmap_milestones_in(
    content: &str,
    mode: impl Into<ScanMode>,
    state_milestone: &str,
) -> Vec<RoadmapMilestone> {
    scan_milestones(content, mode, state_milestone).0
}

/// [`roadmap_milestones_in`], and the line of every heading that names a milestone with
/// that milestone's index, in roadmap order.
fn scan_milestones(
    content: &str,
    mode: impl Into<ScanMode>,
    state_milestone: &str,
) -> (Vec<RoadmapMilestone>, Vec<(usize, usize)>) {
    let mode = mode.into();
    let convention = mode.convention;
    // The optional `(` reads sentriq's `## v0.11 Phases (4-7) — archived`.
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?i)\bphases?\s+\(?({id})\s*[-\x{{2013}}\x{{2014}}]\s*({id})",
            id = PHASE_ID
        ))
        .unwrap()
    });
    static SINGLE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!(r"(?i)\bphase\s+({id})", id = PHASE_ID)).unwrap());
    static ANY_HEADING: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^ {0,3}(#{1,6})[ \t]+(.*?)\s*$").unwrap());
    // A build-phase heading (`#### Build phase 14 (Milestone 3): …`) counts as
    // a phase heading here: otherwise its `(Milestone 3)` reads as a milestone
    // of its own, and its id never joins the enclosing milestone's scope.
    // A spaced-dash heading (`### Phase 2 - Migrate to v2 API`) is a phase
    // heading too, never a `v2` milestone (quick 260926-fi9).
    // Under bracket the `[Pp]hase ` lead is the bracket reader intro
    // ([`BRACKET_INTRO`]); the other conventions keep their exact pattern.
    let local_intro = match convention {
        PhaseIdConvention::Bracket => BRACKET_INTRO,
        PhaseIdConvention::Legacy | PhaseIdConvention::MilestonePrefixed => "[Pp]hase ",
    };
    static PHASE_HEADING: [OnceLock<Regex>; 3] = [const { OnceLock::new() }; 3];
    let phase_heading = per_convention(&PHASE_HEADING, convention, |id| {
        format!(
            r"^ {{0,3}}#{{2,4}}[ \t]+(?:(?i:build)\s+)?{intro}({id})(?:\s*\([^)]*\))?(?::|\s+(?:--|[-\x{{2013}}\x{{2014}}])\s)",
            intro = local_intro,
            id = id
        )
    });
    // The same entry opening as the phase parsers (#5763). Bold stays required
    // here (I-10): widening the milestone scope to plain bullets is not part of
    // this port.
    static PHASE_CHECKLIST: [OnceLock<Regex>; 3] = [const { OnceLock::new() }; 3];
    let phase_checklist = per_convention(&PHASE_CHECKLIST, convention, |id| {
        format!(
            r"{open}(?:~~)?{bold}{intro}({id})",
            open = phase_entry_open("[-*]", false),
            bold = PHASE_ENTRY_BOLD_OPEN,
            intro = phase_intro(convention),
            id = id
        )
    });
    // A heading opens a milestone only when its version token LEADS its text
    // (gsd-core #6149, de0eefe18 / PR #6416, v1.23.0: `MILESTONE_LEADING_PREFIX`
    // in `src/roadmap-parser.cts`; quick task 261124-fox, I-fox-7). Before the
    // token only whitespace, `✅ 📋 🚧`, `*`, the word `Roadmap` and a `[bracket
    // id]` may stand, plus at most ONE bounded `… Milestone [N]:` label, so
    // `## Requirement Coverage (v1.5)` mentions a version without being that
    // milestone. This build keeps its local acceptance of a bare-major `v2`
    // (`### 🚧 v2 Core engine`), which upstream's `v\d+\.\d+` does not read.
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        let filler = r"(?:[\s\x{2705}\x{1F4CB}\x{1F6A7}*]|Roadmap\b|\[[^\]\n]{0,64}\])*";
        Regex::new(&format!(
            r"(?i)^{filler}(?:[\w :'-]{{0,60}}?Milestone\b(?:\s+\d+)?:?{filler})?\bv\d+(\.\d+)*\b"
        ))
        .unwrap()
    });
    static NUMBERED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bMilestone\s+\d").unwrap());
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());

    let endpoint = |text: &str| {
        extract_phase_id(text, PhaseIdConvention::Legacy).and_then(|id| PhaseNum::parse(&id))
    };
    // Under bracket a milestone heading may lead with its `[CODE.MM]` id
    // (`## [GSD.02] v2.0`): the id is the section's identity, not its label, so
    // the label is `v2.0` and STATE.md's `milestone: v2.0` finds it.
    static BRACKET_ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\[[A-Za-z][A-Za-z0-9_]*\.(?:[1-9][0-9]{2,}|[0-9]{2})\][ \t]*").unwrap()
    });
    let cut_label = |text: &str| -> String {
        let text = if convention == PhaseIdConvention::Bracket {
            BRACKET_ID.replacen(text, 1, "")
        } else {
            std::borrow::Cow::Borrowed(text)
        };
        let t = text
            .trim()
            .trim_start_matches(|c: char| !c.is_alphanumeric());
        let t = match t.find(" (") {
            Some(at) => &t[..at],
            None => t,
        };
        t.trim().to_string()
    };
    let marks_progress = |line: &str| {
        line.contains('\u{1F6A7}') || line.to_ascii_lowercase().contains("in progress")
    };

    let mut raw: Vec<(String, RoadmapMilestone)> = Vec::new();
    let mut named_at: Vec<(usize, usize)> = Vec::new();
    let mut push = |label: String, line: &str, singular: bool| -> usize {
        let (mut first, mut last) = match RANGE.captures(line) {
            Some(caps) => (endpoint(&caps[1]), endpoint(&caps[2])),
            None => (None, None),
        };
        if first.is_none() && singular {
            if let Some(caps) = SINGLE.captures(line) {
                first = endpoint(&caps[1]);
                last = first.clone();
            }
        }
        if first.is_none() || last.is_none() {
            first = None;
            last = None;
        }
        raw.push((
            label.clone(),
            RoadmapMilestone {
                label: crate::text::Untrusted::from_untrusted_source(label),
                first,
                last,
                scoped_phases: Vec::new(),
                in_progress: marks_progress(line),
            },
        ));
        raw.len() - 1
    };

    let mut in_ms_section = false;
    // The open heading scope: (heading level, index into `raw`).
    let mut scope: Option<(usize, usize)> = None;
    // Under bracket: the open name-only milestone as (its id `GSD.02`, heading
    // level, index into `raw`), and every such milestone as (index into `raw`,
    // its `MM` as written). It stays open while a version heading nested in it
    // holds `scope`, and takes `scope` back when that one ends.
    let mut scope_bracket: Option<(String, usize, usize)> = None;
    let mut bracket_milestones: Vec<(usize, String)> = Vec::new();
    static BRACKET_LEAD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^\[([A-Z][A-Z0-9_]*)\.([1-9][0-9]{2,}|[0-9]{2})\]").unwrap()
    });
    // `BRACKET_PHASE_TAIL_RE` (`src/roadmap-parser.cts:470-473`): a bracket phase
    // heading is a bracket followed by a number-then-colon (`[GSD.02] 05:`,
    // `[GSD.02] 05.03:`) or by a `Phase` label.
    static BRACKET_PHASE_TAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^\[[A-Z][A-Z0-9_]*\.(?:[1-9][0-9]{2,}|[0-9]{2})\][ \t]*(?:(?i-u:phase)\s+[\w][\w.-]*|[0-9][\w.-]*)(?:\s*\([^)\n]{0,200}\))?\s*:",
        )
        .unwrap()
    });
    let mut scoped: Vec<(usize, String)> = Vec::new();
    let lines: Vec<&str> = content.lines().collect();
    let fenced = fenced_line_mask(&lines);
    // Custom naming: a custom heading is a phase heading here too (so its
    // `(Milestone 2)` tag is no milestone of its own), and a custom id declared
    // under a milestone heading joins that milestone's scope (D-08).
    let custom = mode.custom.then(|| CustomScan::new(&lines, &fenced));
    for (idx, line) in lines.iter().copied().enumerate() {
        // A fenced example opens no milestone and scopes no phase (#5880).
        if fenced[idx] {
            continue;
        }
        if let Some(caps) = ANY_HEADING.captures(line) {
            let level = caps[1].len();
            // A bracket milestone heading: a bracket followed by a name, at level
            // 3 or above (`isBracketMilestoneBoundary`'s depth ceiling).
            let bracket_heading = (convention == PhaseIdConvention::Bracket && level <= 3)
                .then(|| BRACKET_LEAD.captures(&caps[2]))
                .flatten()
                .filter(|_| !BRACKET_PHASE_TAIL.is_match(&caps[2]))
                .map(|b| {
                    (
                        format!("{}.{}", b[1].to_ascii_uppercase(), &b[2]),
                        b[2].to_string(),
                    )
                });
            // A heading naming the open bracket milestone's own id continues it.
            if let (Some((id, _)), Some((open_id, open, at))) = (&bracket_heading, &scope_bracket) {
                if id == open_id {
                    named_at.push((idx, *at));
                    scope = Some((*open, *at));
                    continue;
                }
            }
            if scope.is_some_and(|(open, _)| level <= open) {
                // A nested version milestone gives way to its bracket milestone.
                scope = scope_bracket.as_ref().map(|(_, open, at)| (*open, *at));
            }
            // A bracket phase heading never ends a bracket milestone's section.
            if scope_bracket
                .as_ref()
                .is_some_and(|(_, open, _)| level <= *open)
                && !phase_heading.is_match(line)
            {
                scope = None;
                scope_bracket = None;
            }
            if in_ms_section && MILESTONES_BOUNDARY.is_match(line) {
                in_ms_section = false;
            }
            if MILESTONES_HEADING.is_match(line) {
                in_ms_section = true;
                continue;
            }
            let text = &caps[2];
            let is_phase = phase_heading.is_match(line)
                || custom
                    .as_ref()
                    .is_some_and(|c| c.declared_id(line).is_some());
            if !is_phase
                && (2..=4).contains(&level)
                && (VERSION.is_match(text) || NUMBERED.is_match(text))
            {
                let label = cut_label(text);
                if !label.is_empty() {
                    let at = push(label, line, false);
                    named_at.push((idx, at));
                    scope = Some((level, at));
                }
                continue;
            }
            if !is_phase && (2..=3).contains(&level) {
                if let Some((id, milestone)) = bracket_heading {
                    let label = cut_label(text);
                    if !label.is_empty() {
                        let at = push(label, line, false);
                        named_at.push((idx, at));
                        bracket_milestones.push((at, milestone));
                        scope = Some((level, at));
                        scope_bracket = Some((id, level, at));
                    }
                    continue;
                }
            }
        }

        let phase_id = phase_heading
            .captures(line)
            .or_else(|| phase_checklist.captures(line))
            // Under bracket the scope holds the qualified key the phase list
            // stores (`GSD.02-05`), a malformed bracket id none.
            .and_then(|caps| bracket_number(convention, line, &caps, 1))
            .map(|number| number.trim_end_matches(['.', ',']).to_string())
            .or_else(|| {
                custom.as_ref().and_then(|c| {
                    c.declared_id(line)
                        .or_else(|| c.checklist(line).and_then(|r| r.phase).map(|p| p.number))
                })
            });
        if let (Some(id), Some((_, at))) = (&phase_id, scope) {
            scoped.push((at, super::phase_num::phase_key(id)));
        }

        if in_ms_section {
            let t = line.trim_start();
            if t.starts_with("- ") || t.starts_with("* ") {
                if let Some(caps) = BOLD.captures(line) {
                    let label = caps[1].trim().to_string();
                    if !label.is_empty() {
                        push(label, line, true);
                    }
                }
            }
            continue;
        }
        if line.contains("<summary>") {
            let label = cut_label(&TAGS.replace_all(line, " "));
            if !label.is_empty() {
                push(label, line, false);
            }
        }
    }
    for (at, key) in scoped {
        if let Some((_, m)) = raw.get_mut(at) {
            if !m.scoped_phases.contains(&key) {
                m.scoped_phases.push(key);
            }
        }
    }

    // Under bracket, when no milestone is labelled by STATE's `milestone:`, the
    // first name-only bracket milestone whose `MM` is STATE's major is the
    // active one (`bracketFallbackHeadingMatches`).
    if convention == PhaseIdConvention::Bracket {
        let wanted = state_milestone.trim();
        let named = raw
            .iter()
            .any(|(label, _)| label_names_milestone(label, wanted));
        let after_v = wanted.strip_prefix(['v', 'V']).unwrap_or(wanted);
        let major: String = after_v.chars().take_while(char::is_ascii_digit).collect();
        if !wanted.is_empty() && !named && !major.is_empty() {
            let want = super::phase_identity::canonical_pad(&major);
            let first = bracket_milestones
                .iter()
                .find(|(_, milestone)| *milestone == want);
            if let (Some((at, _)), Some(token)) = (first, wanted.split_whitespace().next()) {
                let label = format!("{token} {}", raw[*at].0);
                raw[*at].1.label = crate::text::Untrusted::from_untrusted_source(label.clone());
                raw[*at].0 = label;
            }
        }
    }

    // Dedupe (PI-7): keep the first entry's label and position.
    let mut out: Vec<(String, RoadmapMilestone)> = Vec::new();
    let mut kept_at: Vec<usize> = Vec::new();
    for (label, m) in raw {
        let seen = out
            .iter()
            .position(|(seen, _)| same_milestone(seen, &label));
        kept_at.push(seen.unwrap_or(out.len()));
        match seen.map(|at| &mut out[at]) {
            Some((_, kept)) => {
                kept.in_progress |= m.in_progress;
                if kept.first.is_none() {
                    kept.first = m.first;
                    kept.last = m.last;
                }
                for key in m.scoped_phases {
                    if !kept.scoped_phases.contains(&key) {
                        kept.scoped_phases.push(key);
                    }
                }
            }
            None => out.push((label, m)),
        }
    }
    let headings = named_at
        .into_iter()
        .map(|(line, at)| (line, kept_at[at]))
        .collect();
    (out.into_iter().map(|(_, m)| m).collect(), headings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_milestone_is_the_in_progress_entry_of_the_milestones_list() {
        let roadmap = "# Roadmap\n\n## Milestones\n\n\
            - ✅ **v1.0 MVP** - Phases 1-3 (shipped 2026-01-01)\n\
            - 🚧 **Milestone 1: Reassessment and decision records** - Phases 1-7 (in progress)\n\
            - 📋 **Milestones 2-5: Build milestones** - build phases 8-18\n\n\
            ## Phases\n\n- [ ] **Phase 1: A** - a\n";
        assert_eq!(
            active_milestone(roadmap).as_deref(),
            Some("Milestone 1: Reassessment and decision records")
        );
        // No section, or nothing in progress: no guess.
        assert_eq!(active_milestone("# Roadmap\n\n- 🚧 **Stray** - x\n"), None);
        assert_eq!(
            active_milestone("## Milestones\n\n- ✅ **v1.0** - shipped\n"),
            None
        );
    }

    #[test]
    fn a_zero_padded_detail_heading_merges_with_its_checklist_entry() {
        // ttbook's shape: checklist `Phase 7.1`, details heading `Phase 07.1`.
        let roadmap = "## Phases\n\n\
            - [x] **Phase 7: Consolidation** - c\n\
            - [ ] **Phase 7.1: Apply rulings (INSERTED)** - apply\n\n\
            ## Phase Details\n\n\
            ### Phase 07: Consolidation\n\n\
            - [x] 07-01-PLAN.md — one\n\n\
            ### Phase 07.1: Apply rulings (INSERTED)\n\n\
            **Depends on**: Phase 7\n\n\
            - [ ] 07.1-01-PLAN.md — a\n\
            - [ ] 07.1-02-PLAN.md — b\n";
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(
            numbers,
            ["7", "7.1"],
            "one row per phase, first spelling kept"
        );
        assert_eq!(phases[0].total_plans, 1);
        assert!(phases[0].completed);
        assert_eq!(phases[1].total_plans, 2);
        assert_eq!(phases[1].depends_on, ["7"]);
    }

    #[test]
    fn a_phase_reference_reduces_to_its_identifier_in_every_written_form() {
        for (written, expected) in [
            ("19", "19"),
            ("Phase 19", "19"),
            ("phase 19", "19"),
            ("PHASE 19", "19"),
            ("#19", "19"),
            ("  **19**  ", "19"),
            ("19-gitsafe-git-blast-radius-envelope", "19"),
            ("Phase 19.", "19"),
            ("20.1", "20.1"),
            ("M-2-something", "M-2"),
        ] {
            assert_eq!(
                extract_phase_id(written, PhaseIdConvention::Legacy).as_deref(),
                Some(expected),
                "`{written}` names phase {expected}. A consumer comparing two \
                 written references by raw equality fires on one spelling and \
                 fails open on every other (WR-06)"
            );
        }

        for nothing in ["", "TBD", "Phase", "—"] {
            assert_eq!(
                extract_phase_id(nothing, PhaseIdConvention::Legacy),
                None,
                "text naming no identifier must yield None so a caller keeps the \
                 raw bytes rather than substituting a guess: {nothing:?}"
            );
        }
    }

    #[test]
    fn milestone_prefixed_plan_rows_count_m_nn_plan_files() {
        let roadmap = "## Phases\n\n\
            - [ ] **Phase 3-01: Alpha** - d\n\n\
            ### Phase 3-01: Alpha\n\n\
            **Goal**: g\n\
            **Depends on**: Nothing\n\n\
            - [x] 03-01-01-PLAN.md — a\n\
            - [ ] 03-01-02-PLAN.md — b\n";
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::MilestonePrefixed);
        let alpha = phases
            .iter()
            .find(|p| p.number == "3-01")
            .expect("phase 3-01");
        assert_eq!((alpha.total_plans, alpha.completed_plans), (2, 1));
    }

    #[test]
    fn milestone_prefixed_extract_phase_id_reads_the_whole_m_nn_id() {
        let mp = PhaseIdConvention::MilestonePrefixed;
        for (written, expected) in [
            ("3-01", "3-01"),
            ("Phase 3-02", "3-02"),
            ("**03-01**", "03-01"),
            ("#3-01", "3-01"),
            ("3-01-alpha-slug", "3-01"),
            ("19-gitsafe-git-blast-radius-envelope", "19"),
            ("Phase 7.1.", "7.1"),
        ] {
            assert_eq!(
                extract_phase_id(written, mp).as_deref(),
                Some(expected),
                "`{written}`"
            );
        }
        assert_eq!(extract_phase_id("TBD", mp), None);
        assert_eq!(
            extract_phase_id("3-01", PhaseIdConvention::Legacy).as_deref(),
            Some("3"),
            "legacy is unchanged"
        );
    }

    // ── quick 260926-gtl: letter-suffixed phase ids (gsd-core #2128 / #4830) ──

    #[test]
    fn letter_suffixed_phase_ids_parse_in_every_recognizer() {
        let roadmap = "## Phases\n\n\
            - [ ] **Phase 12A: Twelve** - d\n\
            - [x] Phase 12A.1: Sub (1/1 plans)\n\n\
            ## Phase Details\n\n\
            ### Phase 23A.1.2: Letter\n\n\
            **Goal**: letter-suffixed goal\n\
            **Depends on**: Phase 12A\n\n\
            Plans:\n\
            - [x] 23A.1.2-01-PLAN.md — one\n";
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(
            numbers,
            ["12A", "12A.1", "23A.1.2"],
            "every recogniser keeps the full letter-suffixed id (upstream \
             PHASE_NUMBER_TOKEN_SOURCE `\\d+[A-Z]?(?:\\.\\d+)*`)"
        );
        assert_eq!(phases[0].name, "Twelve");
        assert_eq!(phases[1].name, "Sub");
        assert!(phases[1].completed);
        assert_eq!((phases[1].total_plans, phases[1].completed_plans), (1, 1));
        let letter = &phases[2];
        assert_eq!(letter.name, "Letter");
        assert_eq!(
            (letter.total_plans, letter.completed_plans),
            (1, 1),
            "a `23A.1.2-01-PLAN.md` checklist item counts toward its phase"
        );
        assert_eq!(letter.depends_on, ["12A"]);

        assert_eq!(
            extract_phase_id("23A.1.2-some-slug", PhaseIdConvention::Legacy).as_deref(),
            Some("23A.1.2")
        );
        assert_eq!(
            extract_phase_id("Phase 12A", PhaseIdConvention::Legacy).as_deref(),
            Some("12A")
        );
        let section = phase_section(roadmap, "23A.1.2").expect("the entry is found");
        assert!(
            section.starts_with("### Phase 23A.1.2: Letter"),
            "{section}"
        );
        assert_eq!(
            goal_of(
                &parse_phase_goals(roadmap, PhaseIdConvention::Legacy),
                "23A.1.2"
            )
            .as_deref(),
            Some("letter-suffixed goal")
        );
    }

    // ── Plan 20-03 Task 3: declared roadmap dependencies ──

    /// Parse a `## Phase Details` entry carrying `depends` as its dependency
    /// line, and return the phase's declared dependencies.
    fn depends_of(depends: &str) -> Vec<String> {
        let content = format!(
            "### Phase 20: Router\n\n**Goal**: something\n**Depends on**: {depends}\n\
             **Requirements**: DRIVE-02\n"
        );
        let phases = parse_roadmap_phases(&content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1, "the fixture declares exactly one phase");
        phases[0].depends_on.clone()
    }

    #[test]
    fn test_depends_on_names_several_phases_in_the_order_written() {
        assert_eq!(
            depends_of("Phase 16, Phase 17, Phase 19"),
            vec!["16", "17", "19"],
            "order written is the order returned"
        );
        // Written out of ascending order, to prove nothing sorts them.
        assert_eq!(depends_of("Phase 19, Phase 16"), vec!["19", "16"]);
    }

    #[test]
    fn test_depends_on_ignores_a_parenthetical_qualifier() {
        assert_eq!(
            depends_of(
                "Phase 16, Phase 17, Phase 19 (and Phase 22 must land before this phase closes)"
            ),
            vec!["16", "17", "19"],
            "a parenthetical qualifier is prose about ordering, not a declared \
             dependency. Promoting `22` out of the aside would state a \
             dependency the roadmap does not"
        );
        assert!(
            depends_of("Nothing (no v2.0 dependencies — parallel-safe, can ship any time)")
                .is_empty(),
            "a bare-number scan would invent a phase `2.0` from the version \
             string `v2.0` and leave the dependency condition unsatisfiable \
             forever"
        );
    }

    #[test]
    fn test_depends_on_absent_line_is_an_empty_list_not_a_guess() {
        let content = "### Phase 20: Router\n\n**Goal**: something\n**Requirements**: DRIVE-02\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert!(
            phases[0].depends_on.is_empty(),
            "an absent line means NO declared dependencies. Inferring `19` from \
             the phase number is the numbering heuristic that drifts from the \
             runtime the driver is driving"
        );
    }

    #[test]
    fn test_depends_on_accepts_every_phase_id_form_and_reads_a_plural_range_as_its_endpoints() {
        assert_eq!(
            depends_of("Phase 0.3, Phase M-2, Phase AB-29"),
            vec!["0.3", "M-2", "AB-29"],
            "the same identifier forms the rest of this file accepts"
        );
        assert_eq!(
            depends_of("Phase 15 only — parallel-eligible with Phases 17-21"),
            vec!["15", "17", "21"],
            "gsd-core 1.15.0 PHASE_DEP_REF (#4764) reads `Phases 17-21` as its \
             range ENDPOINTS only — 17 and 21, never the interior 18-20"
        );
        assert!(depends_of("Nothing").is_empty());
    }

    // ── quick 260926-gtl: gsd-core 1.15.0 PHASE_DEP_REF parity (#4764) ──

    /// Parse `### Phase {row}: X` carrying `text` as its dependency line and
    /// return the declared dependencies of the phase numbered `row`.
    fn depends_of_row(row: &str, text: &str) -> Vec<String> {
        let content = format!("### Phase {row}: X\n\n**Depends on**: {text}\n");
        parse_roadmap_phases(&content, PhaseIdConvention::Legacy)
            .into_iter()
            .find(|p| p.number == row)
            .unwrap_or_else(|| panic!("the fixture declares phase {row}"))
            .depends_on
    }

    #[test]
    fn depends_on_matches_gsd_1_15_dep_phases() {
        // Every value MEASURED 2026-09-26 with the built 1.15.0 oracle's
        // `init manager` dep_phases over a roadmap holding exactly this line.
        let rows: &[(&str, &str, &[&str])] = &[
            ("2", "phase 1", &["1"]),
            (
                "3",
                "Phases 1, 2, and 12A; see 2026-09-14 and sha 8bf403100d",
                &["1", "2", "12A"],
            ),
            ("12A", "Phase 1-3 and Phase 12A", &["1", "3"]),
            ("21", "Phase 15 only — parallel-eligible with Phases 17-21", &["15", "17"]),
            ("22", "Phase 1 & 2, phases 3 to 12A through 20", &["1", "2", "3", "12A", "20"]),
            (
                "22",
                "Phase 15 only — parallel-eligible with Phases 17-21, but must land before Phase 20 closes",
                &["15", "17", "21", "20"],
            ),
            ("07", "Phase 7, Phase 8, phase 08, PHASES 9 AND 10", &["8", "9", "10"]),
            ("12A", "phase 12a, Phase 012A, Phase 11", &["11"]),
            (
                "30",
                "Phase 16 and 17; Phases 18-20; Phase 19. then Phase 21,",
                &["16", "17", "18", "20", "19", "21"],
            ),
            ("14", "Nothing (no v2.0 dependencies — parallel-safe, can ship any time)", &[]),
            ("32", "None", &[]),
        ];
        for (row, text, expected) in rows {
            assert_eq!(
                depends_of_row(row, text),
                expected.to_vec(),
                "phase {row} `**Depends on**: {text}` must read as gsd-core 1.15.0's \
                 router reads it (PHASE_DEP_REF, #4764)"
            );
        }
    }

    #[test]
    fn depends_on_parenthetical_qualifier_stays_stripped_unlike_gsd_1_15() {
        assert_eq!(
            depends_of_row(
                "20",
                "Phase 16, Phase 17, Phase 19 (and Phase 22 must land before this phase closes)"
            ),
            vec!["16", "17", "19"],
            "divergence A (T-20-16): 1.15.0 reads 16, 17, 19, 22 here, and with \
             phase 22's line reading 15, 17, 21, 20 that is a measured 20<->22 \
             cycle making both unsatisfiable. A parenthetical qualifier is never \
             promoted into an identifier"
        );
    }

    #[test]
    fn depends_on_keeps_project_code_prefixed_refs_unlike_gsd_1_15() {
        assert_eq!(
            depends_of_row(
                "31",
                "Subphase 4, Build phases 8-13, Phase M-2, phase 5 through 6"
            ),
            vec!["8", "13", "M-2", "5", "6"],
            "divergence B: 1.15.0 reads 8, 13, 5, 6 — its token has no project-code \
             prefix, so `Phase M-2` is skipped there and kept here"
        );
    }

    /// gsd-core v1.24.0 #6507: negation prose is read EXCEPT as a lead. Every
    /// value here was MEASURED against the installed 1.24.0 `init.manager`
    /// (`Phase 3, and blocks on nothing in Phases 9-11` keeps 3, 9 and 11).
    #[test]
    fn depends_on_still_reads_negation_prose_after_a_dependency() {
        assert_eq!(
            depends_of_row("12", "Phase 3, and blocks on nothing in Phases 9-11"),
            vec!["3", "9", "11"],
            "upstream still reads non-leading negation prose: silently dropping a \
             real dependency is the dangerous direction"
        );
    }

    /// Quick task 261130-mh5 (gsd-core #6507, v1.24.0, I-mh5-4): a value that
    /// LEADS with Nothing or None declares no dependencies; the boundary is the
    /// word, not the prefix, and only the lead counts.
    #[test]
    fn a_leading_nothing_or_none_declares_no_dependencies() {
        for text in [
            "Nothing in this milestone — opportunistic, and blocks on nothing in Phases 9-11",
            "None, but after Phase 9",
            "nothing except Phase 1",
            "NONE — see Phase 4",
        ] {
            assert!(
                depends_of_row("12", text).is_empty(),
                "`{text}` leads with a negation and declares no dependencies"
            );
        }
        // The `**Depends on:**` spelling leaves the closing `**` in the capture.
        let content = "### Phase 12: X\n\n**Depends on:** None, but after Phase 9\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert!(
            phases[0].depends_on.is_empty(),
            "{:?}",
            phases[0].depends_on
        );
        assert_eq!(
            depends_of_row("12", "Phase 9 (Nothing else)"),
            vec!["9"],
            "a parenthetical Nothing is not a lead"
        );
        assert_eq!(
            depends_of_row("12", "Nonesuch Phase 3"),
            vec!["3"],
            "no word boundary after `None`: not a negation"
        );
    }

    #[test]
    fn test_depends_on_is_read_from_this_repositorys_own_roadmap() {
        // The v2.0 milestone archive, not the live ROADMAP.md: closing a
        // milestone collapses the live roadmap's phases into a closed
        // `<details>` block, while the archive is a permanent, committed copy
        // of the roadmap these phases were declared in.
        let roadmap = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".planning")
            .join("milestones")
            .join("v2.0-ROADMAP.md");
        // `expect`, not an early return (IN-07). This file is committed and
        // always present, so the escape hatch bought nothing and cost the one
        // thing the rest of this phase's guards are careful about: a test that
        // cannot read its own subject must fail, not pass having checked
        // nothing.
        let content = std::fs::read_to_string(&roadmap)
            .expect("this repository ships its own .planning/milestones/v2.0-ROADMAP.md");
        let phases = parse_roadmap_phases(&content, PhaseIdConvention::Legacy);
        let find = |number: &str| {
            phases
                .iter()
                .find(|p| p.number == number)
                .unwrap_or_else(|| panic!("the roadmap declares phase {number}"))
        };

        // A phase that declares dependencies, qualifier and all.
        assert_eq!(
            find("20").depends_on,
            vec!["16", "17", "19"],
            "phase 20's line is `Phase 16, Phase 17, Phase 19 (and Phase 22 must \
             land before this phase closes)`"
        );
        assert_eq!(find("16").depends_on, vec!["15"]);
        assert_eq!(find("17").depends_on, vec!["15", "16"]);
        // A phase that declares none: `**Depends on**: Nothing (…)`.
        assert!(
            find("15").depends_on.is_empty(),
            "phase 15 declares `Nothing`, which is an empty list and not an \
             identifier scraped out of the parenthetical"
        );
    }

    #[test]
    fn test_parse_roadmap_phases_real() {
        let content = r#"# Roadmap

- [ ] **Phase 1: Core Infrastructure** - Async TUI foundation
- [ ] **Phase 2: Dashboard and Navigation** - Main project list
- [x] **Phase 3: Live State** - File-watcher auto-refresh
- [ ] **Phase 4: Visualization** - ASCII roadmap
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 4);
        assert!(!phases[0].completed);
        assert_eq!(phases[0].number, "1");
        assert_eq!(phases[0].name, "Core Infrastructure");
        assert!(phases[2].completed);
        assert_eq!(phases[1].name, "Dashboard and Navigation");
        // No plan items listed, so counts should be 0
        assert_eq!(phases[0].total_plans, 0);
        assert_eq!(phases[0].completed_plans, 0);
    }

    #[test]
    fn test_parse_roadmap_empty() {
        let phases = parse_roadmap_phases("", PhaseIdConvention::Legacy);
        assert!(phases.is_empty());
    }

    #[test]
    fn test_parse_roadmap_uppercase_x() {
        let content = "- [X] **Phase 1: Done** - Completed phase\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert!(phases[0].completed);
    }

    #[test]
    fn test_parse_roadmap_with_plan_items() {
        let content = r#"# Roadmap

- [x] **Phase 1: Core Infrastructure** - Foundation

Plans:
- [x] 01-01-PLAN.md -- Project scaffold
- [x] 01-02-PLAN.md -- State reader
- [ ] 01-03-PLAN.md -- Event loop

- [ ] **Phase 2: Dashboard** - Main UI

Plans:
- [x] 02-01-PLAN.md -- Dashboard table
- [ ] 02-02-PLAN.md -- Help overlay
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 2);

        assert_eq!(phases[0].total_plans, 3);
        assert_eq!(phases[0].completed_plans, 2);

        assert_eq!(phases[1].total_plans, 2);
        assert_eq!(phases[1].completed_plans, 1);
    }

    #[test]
    fn test_parse_roadmap_standalone_plan_md() {
        let content = r#"# Roadmap

- [x] **Phase 1: Solo Plan** - Single standalone plan

Plans:
- [x] PLAN.md -- solo plan
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].total_plans, 1);
        assert_eq!(phases[0].completed_plans, 1);
    }

    #[test]
    fn test_parse_roadmap_mixed_standalone_and_numbered() {
        let content = r#"# Roadmap

- [ ] **Phase 3: Mixed** - Both formats

Plans:
- [x] 03-01-PLAN.md -- numbered plan
- [ ] PLAN.md -- standalone plan
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 1);
    }

    #[test]
    fn test_parse_roadmap_heading_form() {
        // `### Phase N: Title` (no checkbox) parses as a phase with completed=false.
        let content = "### Phase 4: Visualization\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].number, "4");
        assert_eq!(phases[0].name, "Visualization");
        assert!(!phases[0].completed);
        assert_eq!(phases[0].description, "");
    }

    #[test]
    fn test_parse_roadmap_heading_levels_and_plans() {
        // `##` and `####` heading levels both parse; plan items after a heading count.
        let content = r#"## Phase 2: Dashboard

Plans:
- [x] 02-01-PLAN.md -- table
- [ ] 02-02-PLAN.md -- overlay

#### Phase 3: Live State
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0].number, "2");
        assert_eq!(phases[0].name, "Dashboard");
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 1);
        assert_eq!(phases[1].number, "3");
        assert_eq!(phases[1].name, "Live State");
    }

    #[test]
    fn test_parse_roadmap_parenthetical_tag() {
        // A parenthetical cluster tag is not part of the number or name.
        let content = "- [ ] **Phase 26 (Cluster B): Title** - desc\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].number, "26");
        assert_eq!(phases[0].name, "Title");
        assert_eq!(phases[0].description, "desc");
    }

    #[test]
    fn test_parse_roadmap_prefixed_ids() {
        // Project-code / milestone-prefixed IDs parse with the prefix intact.
        let content = r#"- [ ] **Phase M-2: Milestone Two** - desc
- [x] **Phase AB-29: Big One** - done
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0].number, "M-2");
        assert_eq!(phases[0].name, "Milestone Two");
        assert_eq!(phases[1].number, "AB-29");
        assert_eq!(phases[1].name, "Big One");
        assert!(phases[1].completed);
    }

    #[test]
    fn test_parse_roadmap_details_wrapped() {
        // Phase + plans nested in a <details> block are still parsed; the
        // <details>/<summary>/</details> wrapper lines are transparent.
        let content = r#"<details>
<summary>Completed phases</summary>

- [x] **Phase 1: Core** - Foundation

Plans:
- [x] 01-01-PLAN.md -- scaffold
- [x] 01-02-PLAN.md -- reader

</details>

- [ ] **Phase 2: Dashboard** - Main UI
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0].number, "1");
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 2);
        assert_eq!(phases[1].number, "2");
    }

    #[test]
    fn test_parse_roadmap_dedupes_summary_and_details() {
        // A standard GSD 1.8.0 roadmap describes each phase twice: once in the
        // summary checklist near the top, once under `## Phase Details`. The two
        // copies must merge into a single entry per phase number.
        let content = r#"# Roadmap

- [x] **Phase 4: Visualization** - ASCII roadmap rendering
- [ ] **Phase 5: Queue** - Batch execution
- [ ] **Phase 6: Sessions** - tmux attach

## Phase Details

### Phase 4: Visualization

Plans:
- [x] 04-01-PLAN.md -- canvas shapes
- [x] 04-02-PLAN.md -- arrow routing

### Phase 5: Queue

Plans:
- [x] 05-01-PLAN.md -- queue model
- [ ] 05-02-PLAN.md -- executor trait

### Phase 6: Sessions
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 3);

        // First-seen order preserved.
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, vec!["4", "5", "6"]);

        // The literal `## Phase Details` heading is not itself a phase.
        assert!(phases.iter().all(|p| p.name != "Details"));

        // Description survives from the checklist form (heading form has none).
        assert_eq!(phases[0].description, "ASCII roadmap rendering");

        // Checkbox survives the merge (heading form always reports false).
        assert!(phases[0].completed);
        assert!(!phases[1].completed);

        // Plan counts come from the detail section, where the plan items live.
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 2);
        assert_eq!(phases[1].total_plans, 2);
        assert_eq!(phases[1].completed_plans, 1);
        assert_eq!(phases[2].total_plans, 0);
    }

    #[test]
    fn test_parse_roadmap_dedupes_details_before_checklist() {
        // Mirror layout: the `### Phase N:` detail heading (with its plan items)
        // appears BEFORE the summary checklist entry for the same phase.
        let content = r#"### Phase 2: Dashboard

Plans:
- [x] 02-01-PLAN.md -- table
- [ ] 02-02-PLAN.md -- overlay

- [x] **Phase 2: Dashboard** - Main project list
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].number, "2");
        // OR rule picks up the later checkbox.
        assert!(phases[0].completed);
        // First-seen copy had an empty description; the later non-empty one fills it.
        assert_eq!(phases[0].description, "Main project list");
        // Max rule keeps the counts from the earlier copy that scanned the plan list.
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 1);
    }

    #[test]
    fn test_parse_roadmap_decimal_id_preserved() {
        // Existing decimal IDs still parse.
        let content = "- [ ] **Phase 0.3: Spike** - explore\n";
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].number, "0.3");
        assert_eq!(phases[0].name, "Spike");
    }

    #[test]
    fn test_parse_roadmap_excludes_strikethrough() {
        // A strikethrough (retired) phase is absent from the returned Vec and
        // does not contribute to any count; real phases are unaffected.
        let content = r#"- [ ] **Phase 1: Real One** - live
- [ ] ~~**Phase 7: Old idea**~~ - abandoned
~~Phase 8: Bare strike~~
- [ ] **Phase 2: Real Two** - live
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 2);
        assert_eq!(phases[0].number, "1");
        assert_eq!(phases[1].number, "2");
        assert!(phases.iter().all(|p| p.number != "7" && p.number != "8"));
    }

    #[test]
    fn struck_words_on_a_phase_line_retire_nothing() {
        let roadmap = "- [ ] **Phase 5: New One** - ~~fast~~ fresh\n\
            - [ ] Phase 6: Plain ~~old~~ name\n\
            - [ ] **Phase 8: X** - replaces ~~Phase 4~~\n\
            - [ ] ~~**Phase 9: Old idea**~~ - abandoned\n\
            - [ ] ~~Phase 15: Retired~~\n\
            - [x] ~~Phase 16~~ - folded into Phase 5\n\n\
            ### Phase 7: Name ~~old~~\n\n\
            #### Build phase 14: A ~~b~~ c\n";
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&phases), ["5", "6", "8", "7"]);
        assert_eq!(phases[0].description, "~~fast~~ fresh");
        assert_eq!(phases[1].name, "Plain ~~old~~ name");
        assert_eq!(phases[2].description, "replaces ~~Phase 4~~");
        assert_eq!(phases[3].name, "Name ~~old~~");
        let planned = parse_planned_build_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&planned), ["14"]);
        assert_eq!(planned[0].name, "A ~~b~~ c");

        let custom = "### Phase AUTH: Login ~~soon~~\n";
        assert_eq!(numbers_of(&parse_roadmap_phases(custom, CUSTOM)), ["AUTH"]);
    }

    #[test]
    fn a_struck_checklist_line_retires_the_phase_of_an_intact_detail_heading() {
        // gsd-core 1.24.0 `state json`: total_phases 2 for the first shape.
        for struck in [
            "- [x] ~~**Phase 2: Two**~~ - folded into Phase 1",
            "- [x] ~~Phase 02~~ - folded into Phase 1",
        ] {
            let roadmap = format!(
                "## Phases\n\n- [ ] **Phase 1: One** - a\n{struck}\n\
                 - [ ] **Phase 3: Three** - c\n\n## Phase Details\n\n\
                 ### Phase 1: One\n\n### Phase 2: Two\n\n### Phase 3: Three\n"
            );
            let phases = parse_roadmap_phases(&roadmap, PhaseIdConvention::Legacy);
            assert_eq!(numbers_of(&phases), ["1", "3"], "{struck}");
        }

        // The number of a retired phase that is used again is a live phase.
        let reused = "- [x] ~~**Phase 2: Old**~~ - dropped\n- [ ] **Phase 2: New** - n\n\n\
            ### Phase 2: New\n";
        let phases = parse_roadmap_phases(reused, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&phases), ["2"]);
        assert_eq!(phases[0].name, "New");

        // A fenced example retires nothing.
        let fenced = "```\n- [x] ~~**Phase 2: Two**~~\n```\n\n### Phase 2: Two\n";
        let phases = parse_roadmap_phases(fenced, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&phases), ["2"]);

        let custom = "- [x] ~~**Phase AUTH: Login**~~\n\n### Phase AUTH: Login\n\n\
            ### Phase API: Calls\n";
        assert_eq!(numbers_of(&parse_roadmap_phases(custom, CUSTOM)), ["API"]);

        let bracket = "- [x] ~~**[GSD.02] 05: Five**~~\n\n### [GSD.02] 05: Five\n\n\
            ### [GSD.02] 06: Six\n";
        assert_eq!(
            numbers_of(&parse_roadmap_phases(bracket, BRACKET)),
            ["GSD.02-06"]
        );
    }

    #[test]
    fn test_parse_roadmap_excludes_backlog_sentinels() {
        // Phase 0 and Phase 999 / 999.x sentinels are excluded; real phases stay.
        let content = r#"- [ ] **Phase 0: Backlog** - pre-milestone
- [ ] **Phase 1: Alpha** - real
- [ ] **Phase 999: Someday** - backlog
- [ ] **Phase 999.2: Later** - backlog
- [ ] **Phase 0.3: Spike** - real decimal
- [ ] **Phase 2: Beta** - real
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, vec!["1", "0.3", "2"]);
        assert!(!numbers.contains(&"0"));
        assert!(!numbers.contains(&"999"));
        assert!(!numbers.contains(&"999.2"));
    }

    #[test]
    fn padded_backlog_sentinels_are_excluded_too() {
        let content = "### Phase 00: Pre-milestone\n### Phase 01: Real\n### Phase 0999.1: Later\n### Phase 00.3: Spike\n";
        let numbers: Vec<String> = parse_roadmap_phases(content, PhaseIdConvention::Legacy)
            .into_iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, ["01", "00.3"]);
    }

    #[test]
    fn test_parse_roadmap_three_real_phases_unaffected() {
        // A normal roadmap of 3 real phases is unchanged by the new filters.
        let content = r#"- [ ] **Phase 1: One** - a
- [x] **Phase 2: Two** - b
- [ ] **Phase M-2: Three** - c
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 3);
        assert_eq!(phases[0].number, "1");
        assert_eq!(phases[1].number, "2");
        assert_eq!(phases[2].number, "M-2");
    }

    #[test]
    fn test_parse_roadmap_mixed_plan_formats() {
        let content = r#"
- [ ] **Phase 3: Live State** - File watching

Plans:
- [ ] 03-01-PLAN.md -- File watcher
- [ ] 03-02-PLAN.md -- Detail view

**UI hint**: yes
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].total_plans, 2);
        assert_eq!(phases[0].completed_plans, 0);
    }

    #[test]
    fn test_roadmap_progress_flat_four_column() {
        let content = r#"# Roadmap

## Progress

| Phase | Plans Complete | Status | Completed |
| --- | --- | --- | --- |
| 1. Alpha | 2/2 | Complete | ✅ |
| 2. Beta | 1/2 | In Progress | |
"#;
        let p = roadmap_progress(content, "").expect("progress table parses");
        assert_eq!(p.total_phases, 2);
        assert_eq!(p.completed_phases, 1);
        assert_eq!(p.total_plans, 4);
        assert_eq!(p.completed_plans, 3);
    }

    #[test]
    fn test_roadmap_progress_status_cell_leading_token_rule() {
        // gsd-core #6170: `Complete` / `Completed` as the leading token, then
        // the end of the cell or a non-word character; prose after it is
        // ignored. `Done` keeps counting (gsdmm's own long-standing extra).
        let table = |status: &str| {
            format!(
                "## Progress\n\n| Phase | Plans Complete | Status |\n| --- | --- | --- |\n| 1. A | 1/1 | {status} |\n"
            )
        };
        for yes in [
            "Complete",
            "complete",
            "COMPLETE",
            "Completed",
            "Complete - shipped early",
            "Complete \u{2014} kept prose",
            "Completed (2026-12-01)",
            "Complete.",
            "Done",
            "done",
        ] {
            let p = roadmap_progress(&table(yes), "").unwrap();
            assert_eq!(p.completed_phases, 1, "{yes:?} should count");
        }
        for no in [
            "Completeness review",
            "Completely",
            "Complete_x",
            "Not started",
            "In Progress",
            "Planned",
            "Deferred",
            "\u{2705} Complete",
            "Done \u{2705}",
            "Done - shipped",
            "",
        ] {
            let p = roadmap_progress(&table(no), "").unwrap();
            assert_eq!(p.completed_phases, 0, "{no:?} should not count");
            assert_eq!(p.total_phases, 1);
        }
    }

    #[test]
    fn test_roadmap_progress_inserted_phase_rows_and_the_order_line() {
        // gsd-core #6506 / #5583: `phase insert` writes a `0/0 | Not started`
        // row and edits a `Phases execute in numeric order:` line inside the
        // Progress section.
        let content = r#"# Roadmap

## Progress

Phases execute in numeric order: 15 → 15.2 → 15.2.1 → 15.3 → 16

| Phase | Plans Complete | Status |
| --- | --- | --- |
| 15.2.1. Hotfix | 0/0 | Not started |
| 15.3. Sibling | 0/0 | Not started |
"#;
        let p = roadmap_progress(content, "").expect("table parses");
        assert_eq!(p.total_phases, 2);
        assert_eq!(p.completed_phases, 0);
        assert_eq!(p.total_plans, 0);
        assert_eq!(p.completed_plans, 0);
    }

    #[test]
    fn test_parse_roadmap_phases_reads_inserted_three_segment_phases() {
        // gsd-core #5583: inserting after `15.2` nests to `15.2.1`;
        // `--sibling` gives `15.3`.
        let content = r#"# Roadmap

- [x] **Phase 15: Base** - done
- [x] **Phase 15.2: Mid** - done
- [ ] **Phase 15.2.1: Hotfix (INSERTED)** - urgent
- [ ] **Phase 15.3: Sibling** - next
- [ ] **Phase 16: After** - later

### Phase 15: Base
**Goal**: g

### Phase 15.2: Mid
**Goal**: g

### Phase 15.2.1: Hotfix (INSERTED)
**Goal**: g

### Phase 15.3: Sibling
**Goal**: g

### Phase 16: After
**Goal**: g
"#;
        let phases = parse_roadmap_phases(content, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["15", "15.2", "15.2.1", "15.3", "16"]);
        assert_eq!(phases[2].name, "Hotfix (INSERTED)");
        assert!(!phases[2].completed);
        assert!(phases[1].completed);
    }

    #[test]
    fn test_roadmap_progress_milestone_grouped_five_column() {
        let content = r#"## Progress

| Phase | Milestone | Plans Complete | Status | Completed |
|---|---|---|---|---|
| 1. Alpha | v1.0 | 2/2 | Complete | ✅ |
| 2. Beta | v1.1 | 0/3 | Planned | |
"#;
        let p = roadmap_progress(content, "").expect("5-column table parses");
        assert_eq!(p.total_phases, 2);
        assert_eq!(p.completed_phases, 1);
        assert_eq!(p.total_plans, 5);
        assert_eq!(p.completed_plans, 2);
    }

    #[test]
    fn test_roadmap_progress_column_reordered() {
        // Columns matched by NAME, not position — a reordered header still parses.
        let content = r#"## Progress

| Status | Completed | Plans Complete | Phase |
| --- | --- | --- | --- |
| Complete | ✅ | 3/3 | 1. Alpha |
| Planned | | 0/2 | 2. Beta |
"#;
        let p = roadmap_progress(content, "").expect("reordered table parses");
        assert_eq!(p.total_phases, 2);
        assert_eq!(p.completed_phases, 1);
        assert_eq!(p.total_plans, 5);
        assert_eq!(p.completed_plans, 3);
    }

    #[test]
    fn test_roadmap_progress_excludes_backlog_row() {
        // A 999.x backlog row is not counted as a phase or plans.
        let content = r#"## Progress

| Phase | Plans Complete | Status | Completed |
| --- | --- | --- | --- |
| 1. Alpha | 2/2 | Complete | ✅ |
| 999. Backlog | 0/9 | Planned | |
"#;
        let p = roadmap_progress(content, "").expect("table parses");
        assert_eq!(p.total_phases, 1);
        assert_eq!(p.completed_phases, 1);
        assert_eq!(p.total_plans, 2);
        assert_eq!(p.completed_plans, 2);
    }

    #[test]
    fn test_roadmap_progress_absent_section_is_none() {
        let content = r#"# Roadmap

- [ ] **Phase 1: Alpha** - no progress table here
"#;
        assert_eq!(roadmap_progress(content, ""), None);
    }

    #[test]
    fn test_roadmap_progress_uninterpretable_header_is_none() {
        // A `## Progress` section whose table lacks the required columns → None.
        let content = r#"## Progress

| Foo | Bar |
| --- | --- |
| a | b |
"#;
        assert_eq!(roadmap_progress(content, ""), None);
    }

    // ── quick 261103-em6: gsd-core #5165 milestone slice ───────────────────

    /// The milestone-grouped Progress table the #5165 tests share: v1.0 has two
    /// complete phases (5 plans), v1.1 one complete of two (1 of 3 plans), and a
    /// v1.1 backlog sentinel row that is never counted.
    const PROGRESS_5165: &str = "# Roadmap\n\n## Progress\n\n\
        | Phase | Milestone | Plans Complete | Status | Completed |\n\
        | --- | --- | --- | --- | --- |\n\
        | 1. A | v1.0 | 2/2 | Complete | x |\n\
        | 2. B | v1.0 | 3/3 | Complete | x |\n\
        | 3. C | v1.1 | 1/1 | Complete | x |\n\
        | 4. D | v1.1 | 0/2 | Planned | |\n\
        | 999.1 Backlog | v1.1 | 0/9 | Planned | |\n";

    fn counts(p: &RoadmapProgress) -> (u32, u32, u32, u32) {
        (
            p.total_phases,
            p.completed_phases,
            p.total_plans,
            p.completed_plans,
        )
    }

    #[test]
    fn progress_5165_slice_counts_only_the_named_milestone_rows() {
        let p = roadmap_progress(PROGRESS_5165, "v1.1").expect("v1.1 has rows");
        assert_eq!(counts(&p), (2, 1, 3, 1));
        let p = roadmap_progress(PROGRESS_5165, "v1.0").expect("v1.0 has rows");
        assert_eq!(counts(&p), (2, 2, 5, 5));
    }

    #[test]
    fn progress_5165_milestone_token_compares_identity_not_spelling() {
        for (raw, want) in [
            ("v1.1", "1.1"),
            ("V1.1", "1.1"),
            (" 1.1 ", "1.1"),
            ("**v1.1**", "1.1"),
            ("`v1.1`", "1.1"),
            ("v1.1 (current)", "1.1"),
            ("[v1.1](ROADMAP.md#v11)", "1.1"),
            ("v1.1:", "1.1"),
            ("v1.10", "1.10"),
            ("v3 (M3)", "3"),
            ("", ""),
            ("   ", ""),
        ] {
            assert_eq!(normalize_milestone_token(raw), want, "token {raw:?}");
        }
        let decorated = PROGRESS_5165
            .replace("| v1.1 | 1/1", "| **v1.1** | 1/1")
            .replace("| v1.1 | 0/2", "| [v1.1](#v11) | 0/2");
        let p = roadmap_progress(&decorated, "v1.1 Beta").expect("v1.1 has rows");
        assert_eq!(counts(&p), (2, 1, 3, 1));
        // `v1.10` is its own milestone, not `v1.1`.
        let with_ten = PROGRESS_5165.replace("| v1.1 | 0/2", "| v1.10 | 0/2");
        let p = roadmap_progress(&with_ten, "v1.1").expect("v1.1 has rows");
        assert_eq!(counts(&p), (1, 1, 1, 1));
        let p = roadmap_progress(&with_ten, "v1.10").expect("v1.10 has rows");
        assert_eq!(counts(&p), (1, 0, 2, 0));
    }

    #[test]
    fn progress_5165_blank_state_milestone_falls_back_to_the_roadmap_in_progress_milestone() {
        let roadmap = format!(
            "# Roadmap\n\n## Milestones\n\n\
            - \u{2705} **v1.0 Alpha** - Phases 1-2\n\
            - \u{1F6A7} **v1.1 Beta** - Phases 3-4 (in progress)\n\n{PROGRESS_5165}"
        );
        let p = roadmap_progress(&roadmap, "").expect("falls back to v1.1");
        assert_eq!(counts(&p), (2, 1, 3, 1));
    }

    #[test]
    fn progress_5165_no_resolvable_milestone_counts_every_row() {
        let p = roadmap_progress(PROGRESS_5165, "").expect("table parses");
        assert_eq!(counts(&p), (4, 3, 8, 6));
    }

    #[test]
    fn progress_5165_named_milestone_without_rows_is_none() {
        assert_eq!(roadmap_progress(PROGRESS_5165, "v9"), None);
    }

    #[test]
    fn progress_5165_table_without_milestone_column_is_not_sliced() {
        let content = "## Progress\n\n\
            | Phase | Plans Complete | Status | Completed |\n\
            | --- | --- | --- | --- |\n\
            | 1. Alpha | 2/2 | Complete | x |\n\
            | 2. Beta | 1/2 | In Progress | |\n";
        let p = roadmap_progress(content, "v1.1").expect("table parses");
        assert_eq!(counts(&p), (2, 1, 4, 3));
    }

    // ── Progress section and Phase cells of gsd-core 1.26.0 ────────────────

    const PROGRESS_HEAD: &str =
        "| Phase | Plans Complete | Status | Completed |\n| --- | --- | --- | --- |\n";

    #[test]
    fn progress_6920_reads_the_section_of_the_current_milestone() {
        let content = format!(
            "# Roadmap\n\n## v1.0 Alpha\n\n### Phase 1: A\n\n## Progress\n\n{PROGRESS_HEAD}\
             | 1. A | 2/2 | Complete | x |\n| 2. B | 1/1 | Complete | x |\n\n\
             ## v2.0 Beta\n\n### Phase 3: C\n\n## Progress\n\n{PROGRESS_HEAD}\
             | 3. C | 1/4 | In Progress | |\n"
        );
        let p = roadmap_progress(&content, "v2.0").expect("v2.0 has a table");
        assert_eq!(counts(&p), (1, 0, 4, 1));
        let p = roadmap_progress(&content, "v1.0").expect("v1.0 has a table");
        assert_eq!(counts(&p), (2, 2, 3, 3));
        let p = roadmap_progress(&content, "v7.0").expect("the first section");
        assert_eq!(counts(&p), (2, 2, 3, 3), "no section names it: the first");
    }

    #[test]
    fn progress_6643_a_milestone_column_picks_the_section_that_names_it() {
        let head = "| Phase | Milestone | Plans Complete | Status |\n| --- | --- | --- | --- |\n";
        let content = format!(
            "# Roadmap\n\n## Progress (old)\n\n{head}| 1. A | v1.0 | 2/2 | Complete |\n\n\
             ## Progress (now)\n\n{head}| 2. B | v2.0 | 0/3 | Planned |\n"
        );
        let p = roadmap_progress(&content, "v2.0").expect("the second section");
        assert_eq!(counts(&p), (1, 0, 3, 0));
        assert_eq!(roadmap_progress(&content, "v3.0"), None, "named by no row");
    }

    #[test]
    fn progress_7265_a_heading_in_an_html_comment_is_no_section() {
        let decoy = format!("## Progress\n\n{PROGRESS_HEAD}| 9. Old | 9/9 | Complete | x |\n");
        let real = format!("## Progress\n\n{PROGRESS_HEAD}| 1. New | 0/2 | Planned | |\n");
        let p = roadmap_progress(&format!("<!--\n{decoy}-->\n\n{real}"), "").expect("the real one");
        assert_eq!(counts(&p), (1, 0, 2, 0));
        for unclosed in [
            "<!-- a note\n\n",
            "```\n<!--\n```\n\n",
            "Prose <!-- quoted\n\n",
        ] {
            let p = roadmap_progress(&format!("{unclosed}{real}"), "").expect(unclosed);
            assert_eq!(
                counts(&p),
                (1, 0, 2, 0),
                "{unclosed:?} hides nothing below it"
            );
        }
    }

    #[test]
    fn progress_6643_phase_cells_name_their_phase_in_every_spelling() {
        let id = |cell: &str, convention| progress_phase_id(cell, convention).map(|p| p.id);
        for cell in [
            "3",
            "3.",
            "3:",
            "3. C",
            "Phase 3: C",
            "**3.** C",
            "**Phase 3:** C",
            "[3. C](#p3)",
            "~~3. C~~",
            "3 - C",
            "3) C",
            "3[ ](#p3)C",
            "*3* C",
            "3*C",
        ] {
            assert_eq!(
                id(cell, PhaseIdConvention::Legacy).as_deref(),
                Some("3"),
                "{cell}"
            );
        }
        for (cell, want) in [
            ("03. C", "03"),
            ("3.1 X", "3.1"),
            ("12A.1: X", "12A.1"),
            ("2FA login", "2FA"),
            ("01-setup", "01-setup"),
        ] {
            assert_eq!(
                id(cell, PhaseIdConvention::Legacy).as_deref(),
                Some(want),
                "{cell}"
            );
        }
        for cell in ["AUTH", "Foundation", "", "Phase", "M-2 X"] {
            assert_eq!(id(cell, PhaseIdConvention::Legacy), None, "{cell}");
        }
        assert_eq!(
            id("3-01 X", PhaseIdConvention::Legacy).as_deref(),
            Some("3")
        );
        assert_eq!(
            id("3-01 X", PhaseIdConvention::MilestonePrefixed).as_deref(),
            Some("3-01")
        );
    }

    #[test]
    fn progress_6643_backlog_cells_are_never_counted_and_id_less_ones_are() {
        let rows = [
            "0",
            "Phase 0",
            "Phase 999: Ice",
            "**999.** Ice",
            "[999.1 Ice](#x)",
            "999-ice",
        ];
        let table: String = rows
            .iter()
            .map(|cell| format!("| {cell} | 0/9 | Planned | |\n"))
            .collect();
        let content = format!(
            "## Progress\n\n{PROGRESS_HEAD}{table}| AUTH | 1/1 | Complete | x |\n| Foundation | 0/1 | Planned | |\n"
        );
        let p = roadmap_progress(&content, "").expect("table parses");
        assert_eq!(counts(&p), (2, 1, 2, 1));
    }

    #[test]
    fn progress_7455_a_phase_in_several_rows_is_complete_when_all_of_them_are() {
        let table = |rows: &str| {
            let p = roadmap_progress(&format!("## Progress\n\n{PROGRESS_HEAD}{rows}"), "");
            counts(&p.expect("table parses"))
        };
        let open = "| 3 | 1/1 | Complete | x |\n| 03 | 0/2 | In Progress | |\n";
        assert_eq!(table(open), (1, 0, 3, 1));
        assert_eq!(
            table(&open.replace("In Progress", "Complete")),
            (1, 1, 3, 1)
        );
        // A plan row decides nothing where the phase has a row of its own.
        let plans = "| 3. C | 2/2 | Complete | x |\n| 3-01 | 0/1 | Planned | |\n";
        assert_eq!(table(plans), (1, 1, 3, 2));
        assert_eq!(
            table("| 3-01 | 1/1 | Complete | |\n| 3-02 | 0/1 | Planned | |\n"),
            (1, 0, 2, 1)
        );
    }

    // ── quick 261103-em6: gsd-core #5761 Progress-section owner ────────────

    const TABLE_5761: &str = "| Phase | Plans Complete | Status | Completed |\n\
        | --- | --- | --- | --- |\n\
        | 1. Real | 1/2 | In Progress | |\n";

    #[test]
    fn progress_5761_fenced_progress_heading_is_not_the_section() {
        let content = format!(
            "# Roadmap\n\n```markdown\n## Progress\n\n\
            | Phase | Plans Complete | Status | Completed |\n\
            | --- | --- | --- | --- |\n\
            | 1. Decoy | 9/9 | Complete | x |\n```\n\n## Progress\n\n{TABLE_5761}"
        );
        let p = roadmap_progress(&content, "").expect("real table");
        assert_eq!(counts(&p), (1, 0, 2, 1));
    }

    #[test]
    fn progress_5761_fenced_heading_does_not_end_the_section() {
        let content = format!("## Progress\n\n```\n## Example\n```\n\n{TABLE_5761}");
        let p = roadmap_progress(&content, "").expect("table found past the fence");
        assert_eq!(counts(&p), (1, 0, 2, 1));
        // An unterminated fence runs to the end: the table inside is still read.
        let content = format!("## Progress\n\n~~~\n# Not a heading\n{TABLE_5761}");
        assert!(roadmap_progress(&content, "").is_some());
    }

    #[test]
    fn progress_5761_progress_tracker_and_suffixed_titles_count() {
        for heading in [
            "## Progress Tracker",
            "## progress (v2.1)",
            "   ## Progress",
            "## Progress ##",
        ] {
            let content = format!("{heading}\n\n{TABLE_5761}");
            let p = roadmap_progress(&content, "")
                .unwrap_or_else(|| panic!("{heading:?} should locate the table"));
            assert_eq!(counts(&p), (1, 0, 2, 1), "{heading:?}");
        }
    }

    #[test]
    fn progress_5761_other_levels_and_words_are_not_the_section() {
        for heading in [
            "## Progression",
            "### Progress",
            "# Progress",
            "    ## Progress",
            "##Progress",
        ] {
            let content = format!("{heading}\n\n{TABLE_5761}");
            assert_eq!(roadmap_progress(&content, ""), None, "{heading:?}");
        }
    }

    #[test]
    fn progress_5761_first_table_with_required_columns_wins() {
        // The wordoclock shape: a milestone summary table first, the per-phase
        // table under a level-3 heading that does not end the section.
        let content = "## Progress\n\n\
            | Milestone | Phases | Plans | Status | Shipped |\n\
            | --- | --- | --- | --- | --- |\n\
            | v2.1 | 4 | 9 | Shipped | x |\n\n\
            ### v2.2 Phase Progress\n\n\
            | Phase | Plans Complete | Status | Completed |\n\
            | --- | --- | --- | --- |\n\
            | 1. A | 2/2 | Complete | x |\n\
            | 2. B | 0/1 | Planned | |\n";
        let p = roadmap_progress(content, "").expect("second table counted");
        assert_eq!(counts(&p), (2, 1, 3, 2));
    }

    #[test]
    fn progress_5761_section_without_matching_table_does_not_fall_through() {
        // #2012: the later `## Archive` table is a decoy, not the Progress table.
        let content = format!(
            "## Progress\n\n\
            | Milestone | Phases | Status |\n| --- | --- | --- |\n| v1 | 3 | Shipped |\n\n\
            ## Archive\n\n{TABLE_5761}"
        );
        assert_eq!(roadmap_progress(&content, ""), None);
    }

    #[test]
    fn progress_5761_headingless_document_is_none() {
        // Upstream scans a headingless document whole; this app returns None so
        // the STATE.md counts stand (inferred, I-1).
        assert_eq!(roadmap_progress(TABLE_5761, ""), None);
    }

    #[test]
    fn progress_rows_with_an_escaped_pipe_or_an_empty_last_cell_count() {
        let content = "## Progress\n\n\
            | Phase | Plans Complete | Status | Completed |\n|---|---|---|---|\n\
            | 3. Parse a \\| b | 2/2 | Complete | 2026-01-01 |\n\
            | 4. Next | 0/1 | Not started||\n";
        assert_eq!(
            roadmap_progress(content, ""),
            Some(RoadmapProgress {
                total_phases: 2,
                completed_phases: 1,
                total_plans: 3,
                completed_plans: 2,
            })
        );
    }

    #[test]
    fn progress_5761_atx_heading_and_fence_mask_edge_cases() {
        assert_eq!(atx_heading("## Progress"), Some((2, "Progress".into())));
        assert_eq!(atx_heading("## Progress ##"), Some((2, "Progress".into())));
        assert_eq!(atx_heading("##"), Some((2, String::new())));
        assert_eq!(atx_heading("## ##"), Some((2, String::new())));
        assert_eq!(atx_heading("## Progress\r"), Some((2, "Progress".into())));
        assert_eq!(atx_heading("    ## Progress"), None);
        assert_eq!(atx_heading("####### seven"), None);
        // A backtick fence whose info string holds a backtick is ordinary text.
        let lines = [
            "```a`b", "## H", "~~~", "x", "```", "~~~~", "y", "~~~", "z", "~~~~", "w",
        ];
        assert_eq!(
            fenced_line_mask(&lines),
            [false, false, true, true, true, true, false, true, true, true, false]
        );
    }

    // ── quick 261103-em6: gsd-core #5763 phase-entry grammar ───────────────
    //
    // Upstream: `src/phase-entry-grammar.cts` and
    // `docs/reference/roadmap-phase-entry.md` (readers #5763, writers #5764).

    fn one_phase(line: &str) -> RoadmapPhase {
        let phases = parse_roadmap_phases(line, PhaseIdConvention::Legacy);
        assert_eq!(phases.len(), 1, "exactly one phase from {line:?}");
        phases.into_iter().next().unwrap()
    }

    #[test]
    fn entry_grammar_5763_newly_accepted_forms() {
        // (line, number, name, completed, description)
        let cases: [(&str, &str, &str, bool, &str); 9] = [
            (
                "-\t[ ] **Phase 1: Tab Gap** - d",
                "1",
                "Tab Gap",
                false,
                "d",
            ),
            (
                "-    [x] **Phase 2: Four Spaces** - d",
                "2",
                "Four Spaces",
                true,
                "d",
            ),
            (
                "- [ ]  **Phase 3: Two After Box** - d",
                "3",
                "Two After Box",
                false,
                "d",
            ),
            ("- [X]**Phase 4: No Gap** - d", "4", "No Gap", true, "d"),
            ("* [ ]\t**Phase 5: Star Tab**", "5", "Star Tab", false, ""),
            (
                "- [ ] ** Phase 6: Spaced Bold** - d",
                "6",
                "Spaced Bold",
                false,
                "d",
            ),
            (
                "- [ ] __Phase 7: Underscore__",
                "7",
                "Underscore",
                false,
                "",
            ),
            ("- [ ]Phase 8: Plain No Gap", "8", "Plain No Gap", false, ""),
            ("\u{FEFF}- [ ] **Phase 9: Bom**", "9", "Bom", false, ""),
        ];
        for (line, number, name, completed, description) in cases {
            let phase = one_phase(line);
            assert_eq!(phase.number, number, "{line:?}");
            assert_eq!(phase.name, name, "{line:?}");
            assert_eq!(phase.completed, completed, "{line:?}");
            assert_eq!(phase.description, description, "{line:?}");
        }
    }

    #[test]
    fn entry_grammar_5763_underscore_bold_closes_only_at_line_end() {
        let phase = one_phase("- [ ] __Phase 1: __init__ helpers__");
        assert_eq!(phase.name, "__init__ helpers");
        // Upstream parity: `__` closes only at the end of the line.
        assert!(
            parse_roadmap_phases("- [ ] __Phase 2: Name__ - tail", PhaseIdConvention::Legacy)
                .is_empty()
        );
    }

    #[test]
    fn entry_grammar_5763_mid_line_mentions_are_not_entries() {
        // Both were entries at HEAD through the unanchored R1.
        for line in [
            "text - [ ] **Phase 1: Mid** - d",
            "> - [ ] **Phase 2: Quoted** - d",
            "See - [x] Phase 3: Plain mention",
        ] {
            assert!(
                parse_roadmap_phases(line, PhaseIdConvention::Legacy).is_empty(),
                "{line:?}"
            );
        }
    }

    #[test]
    fn entry_grammar_5763_gapless_split_and_lone_star_forms_are_not_entries() {
        for line in [
            // No marker gap: not a list item (#5764 row).
            "-[ ] **Phase 1: A** - d",
            "-[ ] Phase 1: A",
            "*[x] **Phase 1: A**",
            // Five spaces after the marker: an indented code block.
            "-     [ ] **Phase 2: B** - d",
            // Marker and box, or box and label, split across a line break.
            "-\n[ ] **Phase 3: C** - d",
            "- [ ]\n**Phase 3: C** - d",
            // A lone `*` is not a bold wrapper.
            "- [ ] *Phase 4: D* - d",
        ] {
            assert!(
                parse_roadmap_phases(line, PhaseIdConvention::Legacy).is_empty(),
                "{line:?}"
            );
        }
    }

    #[test]
    fn entry_grammar_5763_shipped_phases_follow_the_grammar() {
        let roadmap = "<details>\n\
            <summary>v1.0 MVP (Phases 1-4) - SHIPPED 2026-01-01</summary>\n\n\
            *\t[x] **Phase 1: A** - a\n\
            text - [x] **Phase 2: B** - b\n\n\
            </details>\n";
        let shipped = parse_shipped_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(shipped.len(), 1);
        assert_eq!(shipped[0].number, "1");
        assert!(shipped[0].completed);
        assert!(parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy).is_empty());
    }

    #[test]
    fn entry_grammar_5763_milestone_scope_follows_the_grammar() {
        let roadmap = "## v2.0 Current\n\n\
            * [ ] **Phase 9: Nine**\n\
            -\t[x] __Phase 10: Ten__\n\
            see - [ ] **Phase 11: Eleven** here\n";
        let ms = roadmap_milestones(roadmap, PhaseIdConvention::Legacy);
        let current = ms
            .iter()
            .find(|m| m.label.as_raw_for_logic_only() == "v2.0 Current")
            .expect("the v2.0 Current milestone");
        assert_eq!(current.scoped_phases, [phase_key("9"), phase_key("10")]);
    }

    // ── quick 260923-md1: milestone membership ─────────────────────────────

    fn labels(ms: &[RoadmapMilestone]) -> Vec<&str> {
        ms.iter().map(|m| m.label.as_raw_for_logic_only()).collect()
    }

    const REPO_SHAPED: &str = "# Roadmap\n\n## Milestones\n\n\
        - ✅ **v7.0 MVP** - Phases 1-4 (shipped 2026-01-01)\n\
        - ✅ **v8.0 Config** - 10 quick tasks (shipped 2026-02-01)\n\
        - 🚧 **v9.0 Autonomous Orchestration** - Phases 14-23 (in progress)\n\n\
        ## Phases\n\n<details>\n\
        <summary>v7.0 MVP (Phases 01-04) - SHIPPED 2026-01-01</summary>\n\n\
        - [x] **Phase 1: A** - a\n</details>\n\n\
        ### v9.0 Autonomous Orchestration (Phases 14-23)\n\n\
        - [ ] **Phase 14: X** - x\n\n\
        ## Phase Details\n\n### Phase 14: X\n**Depends on**: Nothing\n";

    #[test]
    fn roadmap_milestones_parses_and_dedupes_a_repo_shaped_roadmap() {
        let ms = roadmap_milestones(REPO_SHAPED, PhaseIdConvention::Legacy);
        assert_eq!(
            labels(&ms),
            vec!["v7.0 MVP", "v8.0 Config", "v9.0 Autonomous Orchestration"]
        );
        assert_eq!(ms[0].first, PhaseNum::parse("1"));
        assert_eq!(ms[0].last, PhaseNum::parse("4"));
        assert_eq!(ms[1].first, None, "a bullet without a range still lists");
        assert_eq!(
            ms.iter().map(|m| m.in_progress).collect::<Vec<_>>(),
            vec![false, false, true]
        );
        assert_eq!(milestone_index_of(&ms, "3"), Some(0));
        assert_eq!(milestone_index_of(&ms, "14"), Some(2));
        assert_eq!(milestone_index_of(&ms, "23.1"), Some(2), "decimal rule");
        assert_eq!(milestone_index_of(&ms, "24"), None);
        assert_eq!(milestone_index_of(&ms, "07.5"), None);
    }

    #[test]
    fn roadmap_milestones_heading_scope_covers_the_gsd_template_shape() {
        let content = "## Phases\n\n### 🚧 v8.1 Core (In Progress)\n\n\
            #### Phase 5: Alpha\n#### Phase 6: Beta\n\n\
            ### 📋 v9.2 Next (Planned)\n\n#### Phase 7: Gamma\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), vec!["v8.1 Core", "v9.2 Next"]);
        assert_eq!(milestone_index_of(&ms, "5"), Some(0));
        assert_eq!(milestone_index_of(&ms, "06"), Some(0));
        assert_eq!(milestone_index_of(&ms, "7"), Some(1));
        assert!(ms[0].in_progress);
        assert!(!ms[1].in_progress);
    }

    #[test]
    fn roadmap_milestones_range_includes_inserted_decimals_and_skips_false_headings() {
        let content = "## Milestones\n\n\
            - 🚧 **Milestone 1: Reassessment** - Phases 1-7 (in progress)\n\n\
            ## Notes\n\n### Milestone mapping (decision D10)\n\n- [ ] **Phase 8: Z** - z\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), vec!["Milestone 1: Reassessment"]);
        assert!(ms[0].contains("7.1"));
        assert!(ms[0].contains("07"));
        assert!(!ms[0].contains("8"));
    }

    #[test]
    fn milestone_index_of_prefers_an_exact_range_over_the_decimal_rule() {
        let content = "## Milestones\n\n\
            - ✅ **v1.0 Base** - Phases 1-7 (shipped)\n\
            - 🚧 **v2.0 Next** - Phases 7.1-12 (in progress)\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), vec!["v1.0 Base", "v2.0 Next"]);
        assert_eq!(milestone_index_of(&ms, "7"), Some(0));
        assert_eq!(milestone_index_of(&ms, "7.1"), Some(1), "exact range wins");
        assert_eq!(milestone_index_of(&ms, "7.2"), Some(1));
        assert_eq!(milestone_index_of(&ms, "12"), Some(1));
        assert_eq!(
            milestone_index_of(&ms, "12.1"),
            Some(1),
            "decimal rule still applies"
        );
        assert_eq!(milestone_index_of(&ms, "13"), None);
    }

    #[test]
    fn a_live_phase_is_looked_up_from_the_active_milestone_on() {
        let content = "## Milestones\n\n\
            - ✅ **v1.0 Base** - Phases 1-4 (shipped)\n\
            - 🚧 **v2.0 Next** - Phases 1-3 (in progress)\n\
            - 📋 **v3.0 Later** - Phases 4-6 (planned)\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        for (id, want) in [
            ("1", Some(1)),
            ("3", Some(1)),
            ("3.1", Some(1)),
            ("4", Some(2)),
            ("7", None),
        ] {
            assert_eq!(live_milestone_index_of(&ms, Some(1), id), want, "{id}");
            assert_eq!(
                live_milestone_index_of(&ms, None, id),
                milestone_index_of(&ms, id),
                "{id}"
            );
        }

        let content = "## Milestones\n\n\
            - 🚧 **v1.0 Base** - Phases 1-7 (in progress)\n\
            - 📋 **v2.0 Next** - Phases 7.1-12 (planned)\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        assert_eq!(live_milestone_index_of(&ms, Some(0), "7.1"), Some(1));
        // A phase of an earlier milestone that was never collapsed keeps it.
        assert_eq!(live_milestone_index_of(&ms, Some(1), "3"), Some(0));
    }

    #[test]
    fn roadmap_milestones_singular_phase_only_on_milestone_bullets() {
        let ms = roadmap_milestones(
            "## Milestones\n\n- 📋 **M5 web** - Phase 18 (planned)\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(ms[0].first, PhaseNum::parse("18"));
        assert_eq!(ms[0].last, PhaseNum::parse("18"));
        let ms = roadmap_milestones(
            "## Plan\n\n### v2.0 Launch - see Phase 9\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(labels(&ms), vec!["v2.0 Launch - see Phase 9"]);
        assert_eq!(ms[0].first, None);
    }

    #[test]
    fn split_milestone_label_splits_short_id_from_name() {
        let s = |l: &str| {
            let (a, b) = split_milestone_label(l);
            (a, b)
        };
        assert_eq!(
            s("Milestone 1: Reassessment and decision records"),
            ("M1".into(), "Reassessment and decision records".into())
        );
        assert_eq!(
            s("Milestone 3 \"Supervised live booking\""),
            ("M3".into(), "Supervised live booking".into())
        );
        assert_eq!(s("v7.0 — Foundation"), ("v7.0".into(), "Foundation".into()));
        assert_eq!(s("v8.1"), ("v8.1".into(), String::new()));
        assert_eq!(s("v2.0: Name"), ("v2.0".into(), "Name".into()));
        assert_eq!(s("M3 live booking"), ("M3".into(), "live booking".into()));
    }

    #[test]
    fn active_milestone_index_matches_state_then_falls_back_to_in_progress() {
        let ms = roadmap_milestones(REPO_SHAPED, PhaseIdConvention::Legacy);
        assert_eq!(active_milestone_index(&ms, "v9.0"), Some(2));
        assert_eq!(active_milestone_index(&ms, "v7.0 MVP"), Some(0));
        assert_eq!(active_milestone_index(&ms, ""), Some(2));
        assert_eq!(active_milestone_index(&ms, "v1.7.2"), Some(2));
        let shipped = roadmap_milestones(
            "## Milestones\n\n- ✅ **v1.0** - Phases 1-2 (shipped)\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(active_milestone_index(&shipped, ""), None);
    }

    #[test]
    fn a_colon_after_a_milestones_version_changes_nothing() {
        let headed = "## v1.0: Old\n\n### Phase 4: A\n\n\
            ## v2.0: New\n\n### Phase 5: B\n\n### Phase 6: C\n";
        let ms = roadmap_milestones(headed, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), ["v1.0: Old", "v2.0: New"]);
        for wanted in ["v2.0", "2.0", "v2.0: New", "v2.0 New"] {
            assert_eq!(active_milestone_index(&ms, wanted), Some(1), "{wanted}");
        }

        let listed = format!("## Milestones\n\n- **v2.0 New** - Phases 5-6\n\n{headed}");
        let ms = roadmap_milestones(&listed, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), ["v2.0 New", "v1.0: Old"]);
        assert_eq!(ms[0].first, PhaseNum::parse("5"));
        assert_eq!(ms[0].scoped_phases, ["5", "6"]);
    }

    #[test]
    fn a_numbered_milestone_is_not_found_by_its_first_word() {
        let ms = roadmap_milestones(
            "## Milestones\n\n- **Milestone 1: A** - Phases 1-2\n\
             - **Milestone 2: B** - Phases 3-4\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(active_milestone_index(&ms, "Milestone 2: B"), Some(1));
        assert_eq!(active_milestone_index(&ms, "Milestone 2"), Some(1));
        assert_eq!(active_milestone_index(&ms, "Milestone 3"), None);
    }

    #[test]
    fn roadmap_milestones_never_fails_on_garbage() {
        for junk in [
            "",
            "\u{0}###\n<summary></summary>\n## Milestones\n- **\n",
            "### v\n#### Phase 5:\n- 🚧 **x** - Phases 9-\n",
            "## Milestones\n- **v1** - Phases ab-cd\n### v1 (Phases 3-1)\n",
        ] {
            let _ = roadmap_milestones(junk, PhaseIdConvention::Legacy);
        }
        assert!(roadmap_milestones("", PhaseIdConvention::Legacy).is_empty());
        assert!(
            roadmap_milestones("# Roadmap\n\nJust prose.\n", PhaseIdConvention::Legacy).is_empty()
        );
    }

    // ── Phase 24-01: vendored real-roadmap fixtures ─────────────────────────

    const TTBOOK_ROADMAP: &str = include_str!("../../tests/fixtures/roadmaps/ttbook-ROADMAP.md");

    /// Characterisation guard (Pitfall 1): GSD's own heading grammar does not
    /// recognise `#### Build phase N` headings, so the GSD-facing phase list
    /// must not either. Pinned against the parser as it stood BEFORE build-phase
    /// support landed; it must stay byte-identical.
    #[test]
    fn ttbook_fixture_gsd_phase_list_is_unchanged_by_build_phase_support() {
        let phases = parse_roadmap_phases(TTBOOK_ROADMAP, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["8", "9", "10", "11", "12", "13"]);
        let deps: Vec<Vec<&str>> = phases
            .iter()
            .map(|p| p.depends_on.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            deps,
            vec![
                vec![],
                vec!["8"],
                vec!["8", "9"],
                vec!["8", "9"],
                vec!["9", "10", "11"],
                vec!["12"],
            ]
        );
        let plans: Vec<(u32, u32)> = phases
            .iter()
            .map(|p| (p.total_plans, p.completed_plans))
            .collect();
        assert_eq!(plans, [(9, 0), (0, 0), (0, 0), (0, 0), (0, 0), (0, 0)]);
    }

    #[test]
    fn ttbook_build_phase_headings_parse_as_planned_phases() {
        let planned = parse_planned_build_phases(TTBOOK_ROADMAP, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = planned.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["14", "15", "16", "17", "18"]);
        let names: Vec<&str> = planned.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Guided first run",
                "Scheduled window runs",
                "Messaging client and transcript store",
                "Autonomous responder, staged hold and remote control",
                "Browser frontend",
            ]
        );
        let deps: Vec<Vec<&str>> = planned
            .iter()
            .map(|p| p.depends_on.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(
            deps,
            vec![
                vec!["8", "9", "10", "11", "12", "13"],
                vec!["14"],
                vec!["12", "13"],
                vec!["12", "13", "16"],
                vec!["12"],
            ],
            "`Build phases 8-13` expands to the known ids inside the range; \
             lists and singles read as written"
        );
        assert!(planned
            .iter()
            .all(|p| !p.completed && p.description.is_empty()));
        assert!(planned.iter().all(|p| p.total_plans == 0));
    }

    #[test]
    fn build_phase_headings_are_not_milestones() {
        let ms = roadmap_milestones(TTBOOK_ROADMAP, PhaseIdConvention::Legacy);
        let shorts: Vec<String> = ms
            .iter()
            .map(|m| split_milestone_label(m.label.as_raw_for_logic_only()).0)
            .collect();
        assert_eq!(shorts, ["v1", "v2", "M3", "M4", "M5"]);
        assert!(
            ms.iter()
                .all(|m| !m.label.as_raw_for_logic_only().starts_with("Build phase")),
            "`#### Build phase 14 (Milestone 3): …` is a phase heading, not a milestone"
        );
        for (phase, milestone) in [("14", 2), ("15", 2), ("16", 3), ("17", 3), ("18", 4)] {
            assert_eq!(
                milestone_index_of(&ms, phase),
                Some(milestone),
                "phase {phase}"
            );
        }
        // The heading scope collects them too, independent of the bullet ranges.
        assert_eq!(ms[2].scoped_phases, ["14", "15"]);
        assert_eq!(ms[3].scoped_phases, ["16", "17"]);
        assert_eq!(ms[4].scoped_phases, ["18"]);
    }

    #[test]
    fn a_build_dependency_range_expands_only_to_known_ids() {
        let roadmap = "## Phases\n\n\
            - [ ] **Phase 1: One** - a\n\
            - [ ] **Phase 2: Two** - b\n\
            - [ ] **Phase 4: Four** - d\n\n\
            #### Build phase 5 (Milestone 2): Five\n\n\
            **Depends on**: Build phases 1-4\n\n\
            #### Build phase 6: Six\n\n\
            **Depends on**: Build phases 1-999999999 (and Phase 3 as prose)\n";
        let planned = parse_planned_build_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(planned.len(), 2);
        assert_eq!(
            planned[0].depends_on,
            ["1", "2", "4"],
            "the gap id 3 is not invented from the numeric span"
        );
        assert_eq!(
            planned[1].depends_on,
            ["1", "2", "4", "5", "6"],
            "a huge span is bounded by the known ids; the parenthetical is prose"
        );
    }

    #[test]
    fn a_build_heading_with_no_parenthetical_parses() {
        let roadmap = "### Build phase 3: Plain title\n\n\
            **Depends on**: Phase 2\n\n\
            - [x] 03-01-PLAN.md — a\n\
            - [ ] 03-02-PLAN.md — b\n\n\
            ## Next\n\n- [ ] 03-03-PLAN.md — outside the entry\n";
        let planned = parse_planned_build_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].number, "3");
        assert_eq!(planned[0].name, "Plain title");
        assert_eq!(planned[0].depends_on, ["2"]);
        assert_eq!((planned[0].total_plans, planned[0].completed_plans), (2, 1));
        assert!(
            parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy).is_empty(),
            "GSD's grammar does not see a build heading"
        );
    }

    const DAILY_VOW_ROADMAP: &str =
        include_str!("../../tests/fixtures/roadmaps/daily-vow-ROADMAP.md");
    const SENTRIQ_ROADMAP: &str = include_str!("../../tests/fixtures/roadmaps/sentriq-ROADMAP.md");

    fn goal_of(goals: &HashMap<String, crate::text::Untrusted>, key: &str) -> Option<String> {
        goals
            .get(key)
            .map(|g| g.as_raw_for_logic_only().to_string())
    }

    #[test]
    fn a_goal_is_read_in_both_bold_forms() {
        let roadmap = "### Phase 1: Colon outside\n\n**Goal**: first form\n\n\
            ### Phase 2: Colon inside\n\n**Goal:** second form\n\n\
            ### Phase 3: Lower case\n\n**goal**:   third form  \n";
        let goals = parse_phase_goals(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(goal_of(&goals, "1").as_deref(), Some("first form"));
        assert_eq!(goal_of(&goals, "2").as_deref(), Some("second form"));
        assert_eq!(goal_of(&goals, "3").as_deref(), Some("third form"));
    }

    #[test]
    fn the_first_goal_in_an_entry_wins_and_a_padded_heading_keys_unpadded() {
        let roadmap = "- [ ] **Phase 7: Seven** - s\n\n## Phase Details\n\n\
            ### Phase 07: Seven\n\n**Goal**: the first goal\n**Goal**: a second goal\n\n\
            ### Phase 8: Empty goal\n\n**Goal**:   \n";
        let goals = parse_phase_goals(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(
            goal_of(&goals, "7").as_deref(),
            Some("the first goal"),
            "`### Phase 07:` and checklist `Phase 7` share one key"
        );
        assert!(!goals.contains_key("07"));
        assert!(!goals.contains_key("8"), "an empty goal is skipped");
    }

    #[test]
    fn a_goal_after_the_next_heading_is_not_attributed_upward() {
        let roadmap = "### Phase 1: No goal here\n\n**Depends on**: Nothing\n\n\
            ## Notes\n\n**Goal**: belongs to no phase\n\n\
            #### Build phase 2 (Milestone 2): Planned\n\n**Goal**: a build goal\n";
        let goals = parse_phase_goals(roadmap, PhaseIdConvention::Legacy);
        assert!(
            !goals.contains_key("1"),
            "the Goal line sits after `## Notes`"
        );
        assert_eq!(goal_of(&goals, "2").as_deref(), Some("a build goal"));
        assert_eq!(goals.len(), 1);
    }

    // ── quick 260926-gtl: gsd-core 1.15.0 extractPhaseFieldMultiline parity
    //    (#4731 / #4837). Every expected value MEASURED 2026-09-26 with the
    //    built 1.15.0 oracle's `roadmap get-phase 1` over the same body. ──

    /// The goal of phase 1 when `body` sits alone under `### Phase 1: T` — one
    /// roadmap string per case, so an unbalanced fence cannot leak across.
    fn goal_under_phase_1(body: &str) -> Option<String> {
        let roadmap = format!("### Phase 1: T\n\n{body}\n");
        goal_of(&parse_phase_goals(&roadmap, PhaseIdConvention::Legacy), "1")
    }

    #[test]
    fn a_hard_wrapped_goal_reads_past_the_line_break() {
        // This repository's own ROADMAP `999.4` goal, verbatim.
        let body = "**Goal:** Decide whether the `COVERAGE.md` sub-stage should be read as a *state* parsed\n\
            from frontmatter rather than as a *presence bit*, and change the Pipeline drill-down\n\
            rendering if so.\n\
            **Requirements:** TBD";
        assert_eq!(
            goal_under_phase_1(body).as_deref(),
            Some(
                "Decide whether the `COVERAGE.md` sub-stage should be read as a *state* parsed \
                 from frontmatter rather than as a *presence bit*, and change the Pipeline \
                 drill-down rendering if so."
            ),
            "a hard-wrapped goal continues to the next `**Label**` line, as 1.15.0 reads it"
        );
    }

    #[test]
    fn a_goal_stops_at_the_gsd_1_15_boundaries() {
        let rows: &[(&str, Option<&str>)] = &[
            ("**Goal**: Ship it\n- a bullet", Some("Ship it")),
            ("**Goal**: Ship it\n* a bullet", Some("Ship it")),
            ("**Goal**: Ship it\n+ a bullet", Some("Ship it")),
            (
                "**Goal**: Ship it\n   indented wrap   \n| a | table |",
                Some("Ship it indented wrap"),
            ),
            (
                "**Goal**: Do the thing\n```\nnot this\n```",
                Some("Do the thing"),
            ),
            (
                "**Goal**: Do the thing\n~~~\nnot this\n~~~",
                Some("Do the thing"),
            ),
            ("**Goal:** ```js\nfoo()\n```", None),
            (
                "**Goal** without colon\nwrapped too",
                Some("without colon wrapped too"),
            ),
            ("**Goal**: one\n**requirements**: lower", Some("one")),
            ("**Goal**: eight\n\ntail after blank", Some("eight")),
            (
                "**Goal**: nine\n1. numbered item\nPlans:",
                Some("nine 1. numbered item Plans:"),
            ),
            (
                "**Goal:**\nnext line goal\nwrapped",
                Some("next line goal wrapped"),
            ),
        ];
        for (body, expected) in rows {
            assert_eq!(
                goal_under_phase_1(body).as_deref(),
                *expected,
                "gsd-core 1.15.0 extractPhaseFieldMultiline reads {expected:?} from {body:?}"
            );
        }

        let letter = "### Phase 23A.1.2: K\n\n**Goal**: letter-suffixed\n";
        assert_eq!(
            goal_of(
                &parse_phase_goals(letter, PhaseIdConvention::Legacy),
                "23A.1.2"
            )
            .as_deref(),
            Some("letter-suffixed"),
            "a letter-suffixed phase keys its goal by the full id"
        );
    }

    #[test]
    fn goal_divergences_from_gsd_1_15_are_pinned() {
        assert_eq!(
            goal_under_phase_1("**Goal**: ten\n##### deep heading\nmore").as_deref(),
            Some("ten"),
            "divergence C: 1.15.0 reads `ten ##### deep heading more` (its stop is \
             `#{{1,4}}`); here every heading level already ends the entry"
        );
        assert_eq!(
            goal_under_phase_1("**Goal**:\n**Depends on**: Phase 1"),
            None,
            "divergence D: 1.15.0 reads `**Depends on**: Phase 1` as the goal — its \
             label regex's `\\s*` crosses the empty label line into the next field"
        );
        assert_eq!(
            goal_under_phase_1("**Goal**:   \n\nafter blank"),
            None,
            "divergence D: 1.15.0 reads `after blank` — its `\\s*` crosses the blank \
             line; here continuation starts on the next line and a blank ends it"
        );
    }

    #[test]
    fn fixture_goals_cover_every_detailed_phase() {
        for (name, content, keys) in [
            (
                "daily-vow",
                DAILY_VOW_ROADMAP,
                (18..=23).collect::<Vec<u32>>(),
            ),
            ("sentriq", SENTRIQ_ROADMAP, (9..=12).collect()),
            ("ttbook", TTBOOK_ROADMAP, (8..=18).collect()),
        ] {
            let goals = parse_phase_goals(content, PhaseIdConvention::Legacy);
            assert_eq!(
                goals.len(),
                keys.len(),
                "{name}: one goal per detailed phase"
            );
            for key in keys {
                let goal = goal_of(&goals, &key.to_string())
                    .unwrap_or_else(|| panic!("{name}: phase {key} has a goal"));
                assert!(goal.starts_with("(sanitised)"), "{name} {key}: {goal}");
            }
        }
    }

    // ── Phase 24-01 Task 3: shipped-milestone facts ──

    #[test]
    fn daily_vow_shipped_milestones_are_the_five_before_v1_5() {
        let ms = roadmap_milestones(DAILY_VOW_ROADMAP, PhaseIdConvention::Legacy);
        assert_eq!(
            labels(&ms),
            [
                "v1.0 MVP",
                "v1.1 Hardening & Polish",
                "v1.2 Depth & Intentionality",
                "v1.3 Polish & Follow-through",
                "v1.4 Assessment & Insight",
                "v1.5 Closing the Loop",
            ]
        );
        let shipped = shipped_milestones(&ms, "v1.5");
        assert_eq!(shipped, [true, true, true, true, true, false]);
        let declared: u32 = ms
            .iter()
            .zip(&shipped)
            .filter(|(_, s)| **s)
            .map(|(m, _)| declared_phase_count(m))
            .sum();
        assert_eq!(declared, 17, "Mockup B: `5 milestones · 17 phases shipped`");
    }

    #[test]
    fn sentriq_v0_11_is_shipped_by_version_order() {
        let ms = roadmap_milestones(SENTRIQ_ROADMAP, PhaseIdConvention::Legacy);
        assert_eq!(labels(&ms), ["v0.11 Phases"]);
        assert_eq!(
            ms[0].first,
            PhaseNum::parse("4"),
            "`Phases (4-7)` range is read"
        );
        assert_eq!(ms[0].last, PhaseNum::parse("7"));
        assert_eq!(
            active_milestone_index(&ms, "v0.12"),
            None,
            "no roadmap milestone is v0.12, so shipped-ness comes from version order"
        );
        assert_eq!(shipped_milestones(&ms, "v0.12"), [true]);
        assert_eq!(declared_phase_count(&ms[0]), 4);
    }

    /// gsd-core #6149: a heading that only MENTIONS a version is not a
    /// milestone heading; its phases join no milestone.
    #[test]
    fn a_heading_that_only_mentions_a_version_is_not_a_milestone() {
        let content = "\
## Carried forward to v0.5.0 (inputs, not phases)\n\n\
### Phase 1: Carried\n\n\
## v0.5.0 Search Revamp\n\n\
### Phase 2: Real\n\n\
## Requirement Coverage (v1.5)\n\n\
## Roadmap v2.0: Next\n\n\
### \u{1F6A7} v2 Core engine (In Progress)\n\n\
## Milestone 1: First Milestone v1.0\n\n\
## \u{2705} **v0.4 Shipped**\n";
        let ms = roadmap_milestones(content, PhaseIdConvention::Legacy);
        let ls = labels(&ms);
        assert_eq!(ls.len(), 5, "{ls:?}");
        assert_eq!(ls[0], "v0.5.0 Search Revamp");
        assert!(ls[1].starts_with("Roadmap v2.0"), "{ls:?}");
        assert_eq!(ls[2], "v2 Core engine");
        assert_eq!(ls[3], "Milestone 1: First Milestone v1.0");
        assert!(ls[4].starts_with("v0.4 Shipped"), "{ls:?}");
        assert!(
            ls.iter()
                .all(|l| !l.starts_with("Carried") && !l.starts_with("Requirement")),
            "{ls:?}"
        );
        assert_eq!(
            ms[0].scoped_phases,
            ["2"],
            "phase 2 is the v0.5.0 milestone's"
        );
        assert!(
            ms.iter()
                .all(|m| !m.scoped_phases.contains(&"1".to_string())),
            "phase 1 sits under a mention heading, so it is scoped to no milestone"
        );
    }

    #[test]
    fn ttbook_v1_is_shipped() {
        let ms = roadmap_milestones(TTBOOK_ROADMAP, PhaseIdConvention::Legacy);
        assert_eq!(
            shipped_milestones(&ms, "v2"),
            [true, false, false, false, false]
        );
        assert_eq!(
            declared_phase_count(&ms[0]),
            7,
            "`Phases 1-7.1` counts the integer majors 1..7"
        );
    }

    #[test]
    fn a_milestone_without_range_or_members_is_never_shipped() {
        let ms = roadmap_milestones(
            "## Milestones\n\n\
             - ✅ **v1.0 Old** - shipped long ago\n\
             - ✅ **v1.1 Ranged** - Phases 1-2 (shipped)\n\
             - 🚧 **v2.0 Now** - Phases 3-4 (in progress)\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(shipped_milestones(&ms, "v2.0"), [false, true, false]);
        assert_eq!(
            shipped_milestones(&ms, ""),
            [false, true, false],
            "in-progress fallback"
        );

        // Version order is numeric by segment, never lexicographic.
        let ms = roadmap_milestones(
            "## Plan\n\n### v0.9 Early (Phases 1-2)\n\n### v0.11 Later (Phases 3-4)\n\n\
             ### v0.20 Future (Phases 9-10)\n\n### v0.10 Loose\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(
            labels(&ms),
            ["v0.9 Early", "v0.11 Later", "v0.20 Future", "v0.10 Loose"]
        );
        assert_eq!(shipped_milestones(&ms, "v0.12"), [true, true, false, false]);
        assert_eq!(
            shipped_milestones(&ms, "v0.9 Early"),
            [false, false, false, false]
        );
        assert_eq!(
            shipped_milestones(&ms, "v0.10.1"),
            [true, false, false, false],
            "lexicographically `v0.11` < `v0.10.1`; numerically it is not"
        );
        assert_eq!(
            shipped_milestones(&ms, "v0.20"),
            [true, true, false, false],
            "a STATE milestone the roadmap names ships what is listed before it"
        );
        assert_eq!(
            shipped_milestones(&ms, "Closing the loop"),
            [false; 4],
            "a non-version STATE milestone ships nothing"
        );
    }

    #[test]
    fn declared_phase_count_counts_integer_majors() {
        let ms = roadmap_milestones(
            "## Milestones\n\n\
             - **v1 A** - Phases 1-7.1\n\
             - **v2 B** - Phases 08-13\n\
             - **v3 C** - Phase 14\n\
             - **v4 D** - no phases\n\n\
             ## Later\n\n### Milestone 5 \"E\"\n\n#### Build phase 20: X\n#### Build phase 21: Y\n",
            PhaseIdConvention::Legacy,
        );
        let counts: Vec<u32> = ms.iter().map(declared_phase_count).collect();
        assert_eq!(
            counts,
            [7, 6, 1, 0, 2],
            "range majors, else scoped members, else 0"
        );
    }

    /// T-24-03: the fixtures are excerpts of PRIVATE roadmaps shipped in a
    /// public crate. Every goal body must stay replaced, and no fixture may
    /// carry an absolute home path (see `tests/fixtures/roadmaps/README.md`).
    #[test]
    fn vendored_roadmap_fixtures_are_sanitised() {
        let fixtures = [
            ("daily-vow-ROADMAP.md", DAILY_VOW_ROADMAP),
            (
                "daily-vow-STATE.md",
                include_str!("../../tests/fixtures/roadmaps/daily-vow-STATE.md"),
            ),
            ("sentriq-ROADMAP.md", SENTRIQ_ROADMAP),
            (
                "sentriq-STATE.md",
                include_str!("../../tests/fixtures/roadmaps/sentriq-STATE.md"),
            ),
            ("ttbook-ROADMAP.md", TTBOOK_ROADMAP),
            (
                "ttbook-STATE.md",
                include_str!("../../tests/fixtures/roadmaps/ttbook-STATE.md"),
            ),
            (
                "ttbook-phase13-ROADMAP.md",
                include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-ROADMAP.md"),
            ),
            (
                "ttbook-phase13-STATE.md",
                include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-STATE.md"),
            ),
            (
                "ttbook-phase13-HANDOFF.json",
                include_str!("../../tests/fixtures/roadmaps/ttbook-phase13-HANDOFF.json"),
            ),
        ];
        let mut goal_lines = 0;
        for (name, content) in fixtures {
            assert!(
                !content.contains("/home/"),
                "{name} carries an absolute home path"
            );
            for (no, line) in content.lines().enumerate() {
                if line.contains("**Goal") {
                    goal_lines += 1;
                    assert!(
                        line.contains("(sanitised)"),
                        "{name}:{}: a Goal line lost its `(sanitised)` marker: {line}",
                        no + 1
                    );
                }
            }
        }
        assert_eq!(
            goal_lines,
            6 + 4 + 11 + 11,
            "the guard saw every fixture goal"
        );
    }

    // --- phase_section (debug backlog-content-empty) -----------------------

    #[test]
    fn a_phase_section_keeps_deeper_sub_headings_and_ends_at_a_sibling() {
        let roadmap = "## Backlog\n\n### Phase 999.1: One (BACKLOG)\n\nBody one.\n\n\
                       #### Notes\n\nA sub-heading is part of the entry.\n\n\
                       ### Phase 999.2: Two (BACKLOG)\n\nBody two.\n";
        let one = phase_section(roadmap, "999.1").expect("999.1 has an entry");
        assert!(one.starts_with("### Phase 999.1: One (BACKLOG)"), "{one:?}");
        assert!(
            one.contains("#### Notes") && one.contains("part of the entry"),
            "{one:?}"
        );
        assert!(!one.contains("Body two"), "{one:?}");
        assert!(
            one.ends_with("A sub-heading is part of the entry."),
            "trailing blanks dropped: {one:?}"
        );
    }

    #[test]
    fn a_phase_section_ends_at_a_higher_heading_and_at_a_thematic_break() {
        let roadmap = "### Phase 999.1: One (BACKLOG)\n\nBody one.\n\n## Progress\n\nnot it\n\n\
                       ### Phase 999.2: Two (BACKLOG)\n\nBody two.\n\n* * *\n*footer*\n";
        let one = phase_section(roadmap, "999.1").unwrap();
        assert!(!one.contains("Progress"), "{one:?}");
        let two = phase_section(roadmap, "999.2").unwrap();
        assert!(
            two.contains("Body two.") && !two.contains("footer"),
            "{two:?}"
        );
    }

    #[test]
    fn a_heading_or_break_inside_a_code_fence_does_not_end_the_section() {
        let roadmap = "### Phase 999.1: One (BACKLOG)\n\n```bash\n# a shell comment\n---\n```\n\n\
                       After the fence.\n\n### Phase 999.2: Two (BACKLOG)\n";
        let one = phase_section(roadmap, "999.1").unwrap();
        assert!(
            one.contains("# a shell comment") && one.contains("After the fence."),
            "{one:?}"
        );
        assert!(!one.contains("Phase 999.2"), "{one:?}");
    }

    /// gsd-core #5880 / PR #6291 (v1.22.0): only real ATX phase headings open
    /// an entry, and fenced lines are neither entries nor entry boundaries.
    #[test]
    fn only_real_atx_phase_headings_open_a_phase_entry() {
        let roadmap = "## Phase 1: One\n\n\
            **Depends on**: Nothing\n\n\
            - [ ] 01-01-PLAN.md\n\n\
            ```\n- [x] 01-02-PLAN.md\n```\n\n\
            **Depends on**: Phase 0\n\n\
            \x20  ### Phase 2: Three spaces\n\n\
            #### Phase 3: Four hashes\n\n\
            ##### Phase 5: Level five\n\n\
            ###Phase 6: No space\n\n\
            > ### Phase 7: Quoted\n\n\
            \x20   ### Phase 8: Indented four\n\n\
            ```\n### Phase 9: Example\n- [ ] **Phase 4: Fenced entry**\n```\n\n\
            ~~~\n## Phase 10: Tilde example\n~~~\n";
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = phases.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, vec!["1", "2", "3"], "{phases:?}");
        let one = &phases[0];
        assert_eq!(one.total_plans, 1, "{one:?}");
        assert_eq!(one.completed_plans, 0, "{one:?}");
        assert!(
            one.depends_on.is_empty(),
            "the first Depends on line says Nothing, a later one does not count: {one:?}"
        );
    }

    #[test]
    fn a_build_phase_below_keeps_its_dependencies_and_plans_to_itself() {
        let build = "#### Build phase 9: B\n\n**Depends on**: Build phase 7\n\n\
            - [ ] 09-01-PLAN.md\n";
        for six in [
            "### Phase 6: Last\n\n**Depends on**: Nothing\n\n",
            "- [ ] **Phase 6: Last** - x\n\n",
        ] {
            let roadmap = format!("{six}{build}");
            let phases = parse_roadmap_phases(&roadmap, PhaseIdConvention::Legacy);
            assert_eq!(numbers_of(&phases), ["6"]);
            assert!(phases[0].depends_on.is_empty(), "{phases:?}");
            assert_eq!(phases[0].total_plans, 0, "{phases:?}");
            let planned = parse_planned_build_phases(&roadmap, PhaseIdConvention::Legacy);
            assert_eq!(planned[0].depends_on, ["7"]);
            assert_eq!(planned[0].total_plans, 1);
        }
    }

    #[test]
    fn a_dependency_line_without_a_value_is_not_the_first_one() {
        for empty in ["**Depends on:**", "**Depends on**:", "Depends on:  "] {
            let roadmap = format!("### Phase 4: X\n\n{empty}\n\n**Depends on:** Phase 3\n");
            let phases = parse_roadmap_phases(&roadmap, PhaseIdConvention::Legacy);
            assert_eq!(phases[0].depends_on, ["3"], "{empty:?}");
        }
    }

    #[test]
    fn plan_rows_in_the_template_form_count() {
        let shipped = |second: &str| {
            let roadmap = format!(
                "<details>\n<summary>v1.0 MVP (Phases 1-1) - SHIPPED 2026-01-01</summary>\n\n\
                 ### Phase 1: Old\n\nPlans:\n- [x] 01-01: first\n- [{second}] 01-02: second\n\n\
                 </details>\n"
            );
            let phases = parse_shipped_phases(&roadmap, PhaseIdConvention::Legacy);
            let one = &phases[0];
            (one.completed, one.completed_plans, one.total_plans)
        };
        assert_eq!(shipped("x"), (true, 2, 2));
        assert_eq!(shipped(" "), (false, 1, 2));

        let plans = |content: &str, mode: ScanMode| {
            let phases = parse_roadmap_phases(content, mode);
            (phases[0].completed_plans, phases[0].total_plans)
        };
        let legacy = "### Phase 02.1: A\n\n- [x] 02.1-01: a\n- [ ] 10-12 call\n";
        assert_eq!(plans(legacy, PhaseIdConvention::Legacy.into()), (1, 1));
        let prefixed = "### Phase 03-01: A\n\n- [x] 03-01-01: a\n";
        assert_eq!(plans(prefixed, MP.into()), (1, 1));
        let bracket = "### [GSD.02] 05: A\n\n- [x] GSD.02-05-01: a\n";
        assert_eq!(plans(bracket, BRACKET.into()), (1, 1));
        let custom = "### Phase AUTH: A\n\n- [x] AUTH-01: a requirement\n";
        assert_eq!(plans(custom, CUSTOM), (0, 0));
    }

    #[test]
    fn a_fenced_build_phase_is_an_example() {
        let roadmap = "```\n#### Build phase 14: Example\n```\n\n\
            #### Build phase 15: Real\n\n\
            ```\n# comment\n- [x] 15-09-PLAN.md\n**Depends on**: Build phase 3\n```\n\n\
            **Depends on**: Build phase 2\n\n- [ ] 15-01-PLAN.md\n";
        let planned = parse_planned_build_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&planned), ["15"]);
        assert_eq!(planned[0].depends_on, ["2"]);
        assert_eq!((planned[0].completed_plans, planned[0].total_plans), (0, 1));
    }

    #[test]
    fn a_renumbered_phase_never_shows_the_goal_of_its_shipped_namesake() {
        let shipped = "# Roadmap\n\n<details>\n\
            <summary>v1.0 Old (Phases 1-3) - SHIPPED 2026-01-01</summary>\n\n\
            ### Phase 1: Old\n\n**Goal**: old goal\n\n\
            ### Phase 2: Kept\n\n**Goal**: kept goal\n\n\
            #### Build phase 3: Built\n\n**Goal**: built goal\n\n</details>\n\n";
        let goal = |live: &str, key: &str| {
            parse_phase_goals(&format!("{shipped}{live}"), PhaseIdConvention::Legacy)
                .get(key)
                .map(|g| g.as_raw_for_logic_only().to_string())
        };
        let new = "### Phase 1: New\n\n**Goal**: new goal\n";
        assert_eq!(goal(new, "1").as_deref(), Some("new goal"));
        for live in [
            new,
            "### Phase 1: New\n\nNo goal yet.\n",
            "#### Build phase 1: New\n",
            "- [ ] **Phase 1: New** - fresh\n",
            "- [ ] **Phase 1: New** - fresh\n\n**Goal**: of nobody\n",
        ] {
            assert_ne!(goal(live, "1").as_deref(), Some("old goal"), "{live:?}");
            assert_eq!(goal(live, "2").as_deref(), Some("kept goal"), "{live:?}");
            assert_eq!(goal(live, "3").as_deref(), Some("built goal"), "{live:?}");
            if live != new {
                assert_eq!(goal(live, "1"), None, "{live:?}");
            }
        }
        // With no live phase 1 the shipped one keeps its goal.
        assert_eq!(goal("", "1").as_deref(), Some("old goal"));
    }

    #[test]
    fn a_fenced_example_neither_shadows_a_goal_nor_opens_a_milestone() {
        let roadmap = "# Roadmap\n\n```\n## v9.9 Example milestone\n### Phase 1: Example\n\
            **Goal**: example goal\n```\n\n\
            ## v1.0 Real\n\n\
            ### Phase 1: Real\n\n**Goal**: real goal\n";
        let goals = parse_phase_goals(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(
            goals
                .get("1")
                .map(|g| g.as_raw_for_logic_only().to_string()),
            Some("real goal".to_string()),
            "{goals:?}"
        );
        let milestones = roadmap_milestones(roadmap, PhaseIdConvention::Legacy);
        let labels: Vec<String> = milestones
            .iter()
            .map(|m| m.label.as_raw_for_logic_only().to_string())
            .collect();
        assert!(labels.iter().all(|l| !l.starts_with("v9.9")), "{labels:?}");
        let real = milestones
            .iter()
            .find(|m| m.label.as_raw_for_logic_only().starts_with("v1.0"))
            .expect("the real milestone");
        assert_eq!(real.scoped_phases, vec!["1".to_string()]);
    }

    #[test]
    fn a_phase_section_ends_at_the_next_item_whatever_its_code_holds() {
        for code in [
            "```npm test```",
            "```\n~~~\n### not a heading\n```",
            "````\n```\n````",
        ] {
            let roadmap = format!(
                "### Phase 999.1: One\n\nBefore.\n\n{code}\n\nAfter.\n\n\
                 ### Phase 999.2: Two\n\nOther item.\n"
            );
            let section = phase_section(&roadmap, "999.1").expect("the item");
            assert!(section.ends_with("After."), "{code:?}: {section:?}");
            assert!(section.contains(code), "{section:?}");
        }

        let nested = "### Phase 999.1: One\n\n- step\n\n    ```\n    # comment\n    ```\n\n\
            After.\n\n### Phase 999.2: Two\n";
        let section = phase_section(nested, "999.1").expect("the item");
        assert!(section.ends_with("After."), "{section:?}");
    }

    #[test]
    fn a_phase_section_matches_by_phase_key_and_reports_an_absent_entry_as_none() {
        let roadmap = "### Phase 0999.1: Padded (PROMOTED → v2.0)\n\nPadded body.\n";
        let padded = phase_section(roadmap, "999.1").expect("0999.1 names 999.1");
        assert!(padded.contains("Padded body."), "{padded:?}");
        assert_eq!(phase_section(roadmap, "999.10"), None);
        assert_eq!(phase_section(roadmap, "999.2"), None);
        assert_eq!(phase_section("", "999.1"), None);
    }

    /// quick-260924-drx: the editor jumps to the heading the pane displays —
    /// 1-based, fence-aware, and by phase key like `phase_section`.
    #[test]
    fn a_phase_section_line_is_the_one_based_line_of_its_heading() {
        let roadmap = "# Roadmap\n\n## Backlog\n\n\
                       ```\n### Phase 999.1: inside a fence\n```\n\n\
                       ### Phase 999.10: Ten (BACKLOG)\n\nTen.\n\n\
                       ### Phase 999.1: One (BACKLOG)\n\nOne.\n";
        assert_eq!(phase_section_line(roadmap, "999.1"), Some(13));
        assert_eq!(phase_section_line(roadmap, "999.10"), Some(9));
        assert_eq!(phase_section_line(roadmap, "999.2"), None);
        assert_eq!(phase_section_title(roadmap, "999.2"), None);
        assert_eq!(
            roadmap.lines().nth(12),
            Some("### Phase 999.1: One (BACKLOG)"),
            "fixture self-check: line 13 is the 999.1 heading"
        );
    }

    #[test]
    fn a_phase_section_title_comes_from_every_heading_the_locator_finds() {
        let roadmap = "## Phases\n\n### Phase 3 (v1.0): Third (BACKLOG)\n\n\
                       ### [GSD.02] 05: Fifth\n\n### Phase AUTH: Sign in\n";
        for (id, want) in [
            ("3", "Third (BACKLOG)"),
            ("GSD.02-05", "Fifth"),
            ("auth", "Sign in"),
        ] {
            assert_eq!(
                phase_section_title(roadmap, id).as_deref(),
                Some(want),
                "{id}"
            );
        }
    }

    // ── quick 260926-fi9: shipped-milestone collapses ───────────────────────

    #[test]
    fn ttbook_shipped_v1_lines_parse_as_shipped_phases() {
        let shipped = parse_shipped_phases(TTBOOK_ROADMAP, PhaseIdConvention::Legacy);
        let numbers: Vec<&str> = shipped.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2", "3", "4", "5", "6", "7", "7.1"]);
        let names: Vec<&str> = shipped.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Access and session handling (R1)",
                "Stack and dependency review (R2)",
                "Architecture and data model (R3)",
                "Deployment and operations (R4)",
                "Module redesign (R5)",
                "Domain rules and open facts (R6)",
                "Consolidation",
                "Apply rulings and review findings (INSERTED)",
            ]
        );
        let plans: Vec<(u32, u32)> = shipped
            .iter()
            .map(|p| (p.completed_plans, p.total_plans))
            .collect();
        assert_eq!(
            plans,
            [
                (6, 6),
                (13, 13),
                (8, 8),
                (9, 9),
                (9, 9),
                (8, 8),
                (12, 12),
                (16, 16)
            ]
        );
        assert!(shipped.iter().all(|p| p.completed));
        assert_eq!(shipped[0].description, "completed 2026-09-23; (sanitised)");
        assert!(shipped.iter().all(|p| p.depends_on.is_empty()));
    }

    #[test]
    fn closed_collapses_follow_gsds_marker_rule() {
        let block = |summary: &str| {
            format!(
                "<details>\n{summary}\n\n- [x] Phase 1: One (1/1 plans) - completed 2026-01-01\n\n</details>\n"
            )
        };
        for summary in [
            "<summary>v1.0 MVP (Phases 1-4) - SHIPPED 2026-01-01</summary>",
            "<summary>v1.0 MVP - closed early</summary>",
            "<summary>\u{2705} v1.0 MVP (Phases 1-4)</summary>",
            "<summary>v0.9 Archived notes</summary>",
        ] {
            let roadmap = block(summary);
            let lines: Vec<&str> = roadmap.lines().collect();
            assert!(
                closed_milestone_lines(&lines).iter().all(|c| *c),
                "{summary}: every line of the block, wrappers included, is closed"
            );
            let shipped = parse_shipped_phases(&roadmap, PhaseIdConvention::Legacy);
            assert_eq!(shipped.len(), 1, "{summary}");
            assert!(
                parse_roadmap_phases(&roadmap, PhaseIdConvention::Legacy).is_empty(),
                "{summary}"
            );
        }
        for (why, roadmap) in [
            ("no marker", block("<summary>Completed phases</summary>")),
            (
                "closed and active markers",
                block("<summary>\u{2705} v1.0 done, \u{1F6A7} v1.1 in flight</summary>"),
            ),
            ("no summary", block("")),
            (
                "unterminated",
                "<details>\n<summary>v1.0 SHIPPED</summary>\n\n- [x] Phase 1: One (1/1 plans)\n"
                    .to_string(),
            ),
        ] {
            let lines: Vec<&str> = roadmap.lines().collect();
            assert!(
                closed_milestone_lines(&lines).iter().all(|c| !c),
                "{why}: not a closed collapse"
            );
            assert!(
                parse_shipped_phases(&roadmap, PhaseIdConvention::Legacy).is_empty(),
                "{why}: a plain line outside a closed collapse is not shipped"
            );
        }

        // Outside the block nothing is flagged, and a plan item inside a
        // closed collapse is never credited to the GSD phase above it.
        let roadmap = "### Phase 5: Live\n\n<details>\n<summary>v1 SHIPPED</summary>\n\n\
                       - [x] 01-01-PLAN.md - archived\n</details>\n\n- [ ] 05-01-PLAN.md - live\n";
        let lines: Vec<&str> = roadmap.lines().collect();
        let flags = closed_milestone_lines(&lines);
        assert_eq!(
            flags,
            [false, false, true, true, true, true, true, false, false]
        );
        let live = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(live.len(), 1);
        assert_eq!((live[0].completed_plans, live[0].total_plans), (0, 0));
    }

    // ── quick 260926-fi9 Task 2: every observed shape, both channels ───────

    const V1_ERA_ROADMAP: &str =
        include_str!("../../tests/fixtures/roadmap-shapes/v1-era-ROADMAP.md");

    fn numbers_of(phases: &[RoadmapPhase]) -> Vec<&str> {
        phases.iter().map(|p| p.number.as_str()).collect()
    }

    fn find<'a>(phases: &'a [RoadmapPhase], number: &str) -> &'a RoadmapPhase {
        phases
            .iter()
            .find(|p| p.number == number)
            .unwrap_or_else(|| panic!("phase {number} in {:?}", numbers_of(phases)))
    }

    #[test]
    fn v1_era_fixture_gsd_facing_phases_are_the_live_shapes() {
        let phases = parse_roadmap_phases(V1_ERA_ROADMAP, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&phases), ["12", "13", "13.1", "14", "16"]);

        let p = find(&phases, "12");
        assert_eq!(p.name, "Mu Bold With Dash");
        assert_eq!(p.description, "existing grammar, unchanged");
        assert!(p.completed);
        assert_eq!((p.completed_plans, p.total_plans), (1, 1));
        assert!(p.depends_on.is_empty());

        let p = find(&phases, "13");
        assert_eq!(p.name, "Nu Bold Bare");
        assert_eq!(p.description, "");
        assert!(!p.completed);
        assert_eq!((p.completed_plans, p.total_plans), (0, 1));
        assert_eq!(p.depends_on, ["12"]);

        let p = find(&phases, "13.1");
        assert_eq!(p.name, "Xi Bold Tagged (INSERTED)");
        assert_eq!(p.description, "an inserted phase");
        assert!(!p.completed);
        assert_eq!(p.depends_on, ["13"]);

        let p = find(&phases, "14");
        assert_eq!(p.name, "Omicron Plain Checkbox");
        assert_eq!(p.description, "plain checklist line");
        assert!(p.completed);
        assert_eq!(p.depends_on, ["13.1"]);

        let p = find(&phases, "16");
        assert_eq!(p.name, "Pi Collapsed But Active");
        assert_eq!(p.description, "lives in the active milestone's own block");
        assert!(!p.completed);
    }

    #[test]
    fn v1_era_fixture_shipped_phases_are_every_collapse_shape() {
        let shipped = parse_shipped_phases(V1_ERA_ROADMAP, PhaseIdConvention::Legacy);
        assert_eq!(
            numbers_of(&shipped),
            ["1", "2", "2.1", "3", "4", "5", "6", "07", "08", "9", "10", "11"]
        );
        let facts = |n: &str| {
            let p = find(&shipped, n);
            (
                p.name.as_str(),
                p.description.as_str(),
                p.completed,
                (p.completed_plans, p.total_plans),
            )
        };
        assert_eq!(
            facts("1"),
            ("Alpha Foundation", "completed 2026-01-01", true, (3, 3))
        );
        assert_eq!(
            facts("2"),
            ("Beta Pipeline (R2)", "completed 2026-01-02", true, (13, 13))
        );
        assert_eq!(
            facts("2.1"),
            (
                "Hotfix Insert (INSERTED)",
                "completed 2026-01-03",
                true,
                (2, 2)
            )
        );
        assert_eq!(
            facts("3"),
            (
                "Gamma Views",
                "first subtitle, second subtitle (2026-01-04)",
                true,
                (0, 0)
            )
        );
        assert_eq!(
            facts("4"),
            ("Delta Listing", "rescoped; carried to v1.1", false, (0, 0))
        );
        assert_eq!(
            facts("5"),
            ("Epsilon Widgets", "completed 2026-02-01", true, (3, 3))
        );
        assert_eq!(
            facts("6"),
            (
                "Zeta Wiring",
                "Wire the parts (completed 2026-02-02)",
                true,
                (0, 0)
            )
        );
        assert_eq!(facts("07"), ("Eta Accuracy", "", true, (5, 5)));
        assert_eq!(facts("08"), ("Theta Cleanup", "", true, (1, 1)));
        assert_eq!(facts("9"), ("Iota Detail Heading", "", true, (2, 2)));
        assert_eq!(facts("10"), ("Kappa Unplanned", "", false, (0, 0)));
        assert_eq!(
            facts("11"),
            (
                "Lambda Tail",
                "SKIPPED (conditional, accuracy sufficient)",
                true,
                (0, 0)
            )
        );
    }

    #[test]
    fn v1_era_channels_share_no_key_and_negative_shapes_never_parse() {
        let live: std::collections::HashSet<String> =
            parse_roadmap_phases(V1_ERA_ROADMAP, PhaseIdConvention::Legacy)
                .iter()
                .map(|p| phase_key(&p.number))
                .collect();
        for p in parse_shipped_phases(V1_ERA_ROADMAP, PhaseIdConvention::Legacy) {
            assert!(
                !live.contains(&phase_key(&p.number)),
                "{} in both channels",
                p.number
            );
        }

        let negatives = [
            "### Phase 3 Implementation Scope",
            "**Phase 1 count:** 21 requirements (v1.0)",
            "**Phase 12** below, rather than being archived unfinished.",
            "1. **Phase 13 contains the one-way door** and must land first.",
            "  - Phase 14's oracle encodes a declared divergence.",
            "- [ ] Phase 12+: TBD — define via a later milestone",
            "**Depends on**: Phase 3",
            "Depends on: Phase 3",
            "| CHAIN-01..08 | 8 | Phase 4 |",
            "| **Gate 1** gate | Phase 1 | x |",
            "| 1. Name | 3/3 | Complete | 2026-01-01 |",
            "<summary>\u{2705} v1.0 MVP (Phases 1-4) — SHIPPED 2026-01-10</summary>",
        ];
        for line in negatives {
            assert!(
                parse_roadmap_phases(line, PhaseIdConvention::Legacy).is_empty(),
                "current region: {line}"
            );
            let collapsed =
                format!("<details>\n<summary>v0 SHIPPED</summary>\n\n{line}\n\n</details>\n");
            assert!(
                parse_shipped_phases(&collapsed, PhaseIdConvention::Legacy).is_empty(),
                "closed region: {line}"
            );
            assert!(
                parse_roadmap_phases(&collapsed, PhaseIdConvention::Legacy).is_empty(),
                "closed region: {line}"
            );
        }
        // A bare `Phase N:` line is prose outside a closed collapse.
        let bare = "Phase 20: a bare line outside any closed milestone is prose, not a phase";
        assert!(parse_roadmap_phases(bare, PhaseIdConvention::Legacy).is_empty());
        assert!(parse_shipped_phases(bare, PhaseIdConvention::Legacy).is_empty());
    }

    /// This repository's own v1.0-v1.2 history is written as bare
    /// `Phase 01: Name (3 plans, complete)` lines inside SHIPPED collapses.
    #[test]
    fn this_repositorys_own_shipped_history_parses_as_shipped_phases() {
        let roadmap = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".planning")
            .join("ROADMAP.md");
        let content = std::fs::read_to_string(&roadmap)
            .expect("this repository ships its own .planning/ROADMAP.md");
        let shipped = parse_shipped_phases(&content, PhaseIdConvention::Legacy);
        let expected: Vec<String> = (1..=13).map(|n| format!("{n:02}")).collect();
        let numbers = numbers_of(&shipped);
        assert!(
            numbers.len() >= expected.len() && numbers[..expected.len()] == expected[..],
            "{numbers:?}"
        );
        let first = &shipped[0];
        assert_eq!(first.name, "Project Foundation");
        assert_eq!((first.completed_plans, first.total_plans), (3, 3));
        assert!(first.completed);

        let live: std::collections::HashSet<String> =
            parse_roadmap_phases(&content, PhaseIdConvention::Legacy)
                .iter()
                .map(|p| phase_key(&p.number))
                .collect();
        for id in &expected {
            assert!(
                !live.contains(&phase_key(id)),
                "{id} leaked into the GSD-facing list"
            );
        }
    }

    #[test]
    fn dash_headings_are_phase_entries_with_goals_and_sections_never_milestones() {
        let roadmap = "## Phase Details\n\n\
                       ### Phase 2 — Two\n\n**Goal**: the dash goal\n\n\
                       ### Phase 3 -- Three\n\n**Goal**: double dash\n\n\
                       ### Phase 4 – Four\n\n**Goal**: en dash\n\n\
                       ### Phase 5 - Five\n\n**Goal**: hyphen\n";
        let goals = parse_phase_goals(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(goal_of(&goals, "2").as_deref(), Some("the dash goal"));
        assert_eq!(goal_of(&goals, "3").as_deref(), Some("double dash"));
        assert_eq!(goal_of(&goals, "4").as_deref(), Some("en dash"));
        assert_eq!(goal_of(&goals, "5").as_deref(), Some("hyphen"));
        let two = phase_section(roadmap, "2").expect("the dash heading opens an entry");
        assert!(two.starts_with("### Phase 2 — Two"), "{two:?}");
        assert!(!two.contains("Three"), "{two:?}");
        let phases = parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&phases), ["2", "3", "4", "5"]);
        assert_eq!(phases[0].name, "Two");

        let ms = roadmap_milestones(
            "## Plan\n\n### Phase 2 - Migrate to v2 API\n\n### Phase 3 Implementation Scope\n",
            PhaseIdConvention::Legacy,
        );
        assert!(ms.is_empty(), "{:?}", labels(&ms));
        assert!(parse_roadmap_phases(
            "### Phase 3 Implementation Scope\n",
            PhaseIdConvention::Legacy
        )
        .is_empty());
    }

    #[test]
    fn bold_lines_parse_with_any_tail_and_the_existing_grammar_is_unchanged() {
        let bare = parse_roadmap_phases("- [ ] **Phase 2: Name**\n", PhaseIdConvention::Legacy);
        assert_eq!(numbers_of(&bare), ["2"]);
        assert_eq!(bare[0].name, "Name");
        assert_eq!(bare[0].description, "");

        // A `--` tail is the existing grammar's: it keeps the second dash, as
        // it always has.
        let dashed = parse_roadmap_phases(
            "- [x] **Phase 3: Three** -- desc\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(dashed[0].description, "- desc");
        assert!(dashed[0].completed);

        let tagged = parse_roadmap_phases(
            "- [ ] **Phase 03.1: Tagged** (INSERTED) - desc\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(tagged[0].name, "Tagged (INSERTED)");
        assert_eq!(tagged[0].description, "desc");

        let tallied = parse_roadmap_phases(
            "- [x] **Phase 4: Four** (2/3 plans) — completed 2026-01-01\n",
            PhaseIdConvention::Legacy,
        );
        assert_eq!(tallied[0].description, "completed 2026-01-01");
        assert_eq!((tallied[0].completed_plans, tallied[0].total_plans), (2, 3));

        let retired = parse_roadmap_phases(
            "- [ ] ~~**Phase 5: Gone**~~ (dropped)\n",
            PhaseIdConvention::Legacy,
        );
        assert!(retired.is_empty());
    }

    // --- quick-261105-e7v: gsd-core's milestone-prefixed `M-NN` ids ---------

    const MP: PhaseIdConvention = PhaseIdConvention::MilestonePrefixed;

    #[test]
    fn milestone_prefixed_checklists_and_headings_read_the_whole_m_nn_id() {
        for line in [
            "- [ ] **Phase 3-01: Alpha** - d",
            "- [ ] **Phase 3-01: Alpha**",
            "- [x] Phase 3-01: Alpha",
            "### Phase 3-01: Alpha",
        ] {
            let phases = parse_roadmap_phases(line, MP);
            assert_eq!(phases.len(), 1, "{line:?}");
            assert_eq!(phases[0].number, "3-01", "{line:?}");
            assert_eq!(phases[0].name, "Alpha", "{line:?}");
        }
        assert!(parse_roadmap_phases("- [x] Phase 3-01: Alpha", MP)[0].completed);
        assert!(!parse_roadmap_phases("- [ ] **Phase 3-01: Alpha**", MP)[0].completed);

        // A checklist `3-01` and a padded heading `03-01` are one row.
        let merged = parse_roadmap_phases(
            "- [ ] **Phase 3-01: Alpha** - d\n\n### Phase 03-01: Alpha\n",
            MP,
        );
        assert_eq!(merged.len(), 1);

        // Everything that is not an M-NN id reads as before.
        let mixed = parse_roadmap_phases("### Phase 3: Gamma\n### Phase 07.1: X\n", MP);
        let numbers: Vec<&str> = mixed.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["3", "07.1"]);
    }

    #[test]
    fn milestone_prefixed_lines_are_not_phases_by_default() {
        let content = "- [ ] **Phase 3-01: Alpha** - d\n### Phase 3-01: Alpha\n\
                       ### Phase 3: Gamma\n### Phase 07.1: X\n";
        let numbers: Vec<String> = parse_roadmap_phases(content, PhaseIdConvention::Legacy)
            .into_iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, ["3", "07.1"]);
        assert!(parse_roadmap_phases(content, MP)
            .iter()
            .any(|p| p.number == "3-01"));
    }

    #[test]
    fn milestone_prefixed_phases_band_under_their_milestone() {
        let content = "## Milestones\n\n- \u{1F6A7} **v3.0 Alpha** - in progress\n\n\
            ## v3.0 Alpha\n\n### Phase 3-01: Migrate to v2 API\n\n\
            - [ ] **Phase 3-02: Beta**\n";
        let ms = roadmap_milestones(content, MP);
        assert_eq!(
            labels(&ms),
            vec!["v3.0 Alpha"],
            "the phase heading is not a milestone"
        );
        assert_eq!(milestone_index_of(&ms, "3-01"), Some(0));
        assert_eq!(milestone_index_of(&ms, "3-02"), Some(0));
    }

    #[test]
    fn milestone_prefixed_sentinels_and_progress_rows() {
        let content = "- [ ] **Phase 999-01: Icebox**\n- [ ] **Phase 0-01: Prelude**\n\
                       - [ ] **Phase 3-01: Alpha**\n- [ ] **Phase 0.3: Real**\n";
        let numbers: Vec<String> = parse_roadmap_phases(content, MP)
            .into_iter()
            .map(|p| p.number)
            .collect();
        assert_eq!(numbers, ["3-01", "0.3"], "0.3 stays a real phase");

        let table = "## Progress\n\n| Phase | Plans Complete | Status | Completed |\n\
                     | --- | --- | --- | --- |\n\
                     | 3-01. Alpha | 1/1 | Complete | x |\n\
                     | 3-02. Beta | 0/2 | Not started | |\n\
                     | 999-01. Icebox | 0/0 | Backlog | |\n";
        let p = roadmap_progress_in(table, "", MP).expect("table parses");
        assert_eq!(counts(&p), (2, 1, 3, 1));
        let p = roadmap_progress(table, "").expect("table parses");
        assert_eq!(
            counts(&p),
            (1, 0, 3, 1),
            "plans of phase 3 in every other project"
        );
    }

    #[test]
    fn milestone_prefixed_depends_on_keeps_upstream_range_endpoints() {
        // gsd-core 1.20.1 reads `Phase 3-01` as the endpoints `3` and `01`
        // (oracle `dep_phases ["3","01"]`, `deps_satisfied` false): a
        // deliberate, fail-closed non-change pinned here (upstream 30322c042).
        let content = "### Phase 3-02: Beta\n\n**Depends on**: Phase 3-01\n";
        let phases = parse_roadmap_phases(content, MP);
        assert_eq!(phases.len(), 1);
        assert_eq!(phases[0].depends_on, ["3", "01"]);
    }

    #[test]
    fn milestone_prefixed_goals_shipped_and_sections_read_m_nn_headings() {
        let roadmap = "### Phase 3-01: Alpha\n\n**Goal**: ship the alpha\n\n\
                       ### Phase 3-02: Beta\n\n**Goal**: ship the beta\n";
        let goals = parse_phase_goals(roadmap, MP);
        assert_eq!(goal_of(&goals, "3-01").as_deref(), Some("ship the alpha"));
        assert_eq!(goal_of(&goals, "3-02").as_deref(), Some("ship the beta"));
        assert!(parse_phase_goals(roadmap, PhaseIdConvention::Legacy).is_empty());

        let shipped_roadmap = "<details>\n<summary>v2.0 MVP - SHIPPED 2026-01-01</summary>\n\n\
                               Phase 2-01: Done (3 plans, complete)\n\n</details>\n";
        let shipped = parse_shipped_phases(shipped_roadmap, MP);
        assert_eq!(shipped.len(), 1);
        assert_eq!(shipped[0].number, "2-01");
        assert!(shipped[0].completed);

        let section = phase_section(roadmap, "3-01").expect("the 3-01 section");
        assert!(section.starts_with("### Phase 3-01: Alpha"));
        assert!(section.contains("ship the alpha"));
        assert!(!section.contains("Beta"));
    }

    // ---- custom naming (`phase_naming: "custom"`) ----------------------------

    const CUSTOM: ScanMode = ScanMode {
        convention: PhaseIdConvention::Legacy,
        custom: true,
    };

    fn numbers(phases: &[RoadmapPhase]) -> Vec<&str> {
        phases.iter().map(|p| p.number.as_str()).collect()
    }

    #[test]
    fn custom_headings_declare_phases_with_name_goal_and_section() {
        let roadmap = "# Roadmap\n\n## Phases\n\n\
                       ### Phase PRODUCT-BOUNDARY: Product boundary\n\n**Goal**: draw the line\n\n\
                       ### Phase AUTH (Cluster B): Login\n\n**Goal**: sign in\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!(numbers(&phases), ["PRODUCT-BOUNDARY", "AUTH"]);
        assert_eq!(phases[0].name, "Product boundary");
        assert_eq!(phases[1].name, "Login");
        let goals = parse_phase_goals(roadmap, CUSTOM);
        assert_eq!(
            goal_of(&goals, "PRODUCT-BOUNDARY").as_deref(),
            Some("draw the line")
        );
        assert_eq!(goal_of(&goals, "AUTH").as_deref(), Some("sign in"));
        let section = phase_section(roadmap, "AUTH").expect("the AUTH section");
        assert!(section.starts_with("### Phase AUTH (Cluster B): Login"));
        assert!(section.contains("sign in") && !section.contains("draw the line"));
        // Folded: the alias finds the same entry.
        assert!(phase_section(roadmap, "auth").is_some());
        // Without custom naming the same ROADMAP yields no phase and no goal.
        assert!(parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy).is_empty());
        assert!(parse_phase_goals(roadmap, PhaseIdConvention::Legacy).is_empty());
    }

    #[test]
    fn a_checklist_bullet_ticks_a_declared_custom_id_and_declares_nothing() {
        let roadmap = "## Phases\n\n\
                       - [x] **Phase AUTH: Login**\n\
                       - [ ] **Phase GHOST: Nobody declares me**\n\n\
                       ### Phase AUTH: Login\n\n**Goal**: g\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!(
            numbers(&phases),
            ["AUTH"],
            "an undeclared bullet adds no phase"
        );
        assert!(
            phases[0].completed,
            "the bullet marks the declared id complete"
        );
        assert_eq!(
            phases[0].name, "Login",
            "the heading's name fills the bullet's"
        );
    }

    #[test]
    fn a_custom_heading_needs_two_to_four_hashes_a_colon_and_a_clean_token() {
        let roadmap = "# Phase TOP: level one\n\
                       ##### Phase DEEP: level five\n\
                       \x20   ### Phase INDENT: four spaces\n\
                       ### Phase NOCOLON Login\n\
                       ### Phase BEL\u{7}: control character\n\
                       ### Phase ZW\u{200b}X: invisible character\n\
                       ### Phase a/b: path part\n\
                       ```\n### Phase FENCED: inside a fence\n```\n\
                       ## Phase TWO: level two\n\
                       #### Phase FOUR: level four\n\
                       \x20  ### Phase THREE: three spaces\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!(numbers(&phases), ["TWO", "FOUR", "THREE"]);
        assert_eq!(
            custom_heading_ids(roadmap),
            ["TWO", "FOUR", "THREE"],
            "the declared ids read the same grammar"
        );
    }

    #[test]
    fn an_empty_or_custom_free_roadmap_yields_no_custom_phase() {
        assert!(parse_roadmap_phases("", CUSTOM).is_empty());
        assert!(custom_heading_ids("").is_empty());
        assert!(parse_roadmap_phases("# Roadmap\n\nNothing here.\n", CUSTOM).is_empty());
    }

    #[test]
    fn custom_ids_fold_with_unicode_lowercase() {
        let roadmap = "### Phase \u{c9}TAPE-1: One\n\n### Phase \u{e9}tape-1: Again\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!(
            numbers(&phases),
            ["\u{c9}TAPE-1"],
            "one id, the first spelling"
        );
        assert_eq!(custom_heading_ids(roadmap), ["\u{c9}TAPE-1"]);
    }

    #[test]
    fn a_numeric_only_custom_roadmap_reads_exactly_like_a_sequential_one() {
        let roadmap = "## Phases\n\n- [x] **Phase 1: A** - a\n- [ ] **Phase 2.1: B** - b\n\n\
                       ### Phase 1: A\n\n**Goal**: ga\n**Depends on**: Nothing\n\n\
                       ### Phase 2.1: B\n\n**Goal**: gb\n**Depends on**: Phase 1\n\n\
                       - [ ] 2.1-01-PLAN.md\n\n\
                       ### Phase 999: Backlog\n\n### Phase 0.5: Pre\n\n\
                       ### Phase 3:Glued\n";
        assert_eq!(
            parse_roadmap_phases(roadmap, CUSTOM),
            parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy)
        );
        assert_eq!(
            parse_phase_goals(roadmap, CUSTOM)
                .keys()
                .collect::<std::collections::BTreeSet<_>>(),
            parse_phase_goals(roadmap, PhaseIdConvention::Legacy)
                .keys()
                .collect::<std::collections::BTreeSet<_>>()
        );
        assert_eq!(
            roadmap_milestones(roadmap, CUSTOM),
            roadmap_milestones(roadmap, PhaseIdConvention::Legacy)
        );
        // Sentinels stay excluded; a custom id is no sentinel.
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!(
            numbers(&phases),
            ["1", "2.1", "0.5"],
            "999 is a sentinel, 0.5 is not"
        );
        let with_custom = parse_roadmap_phases("### Phase 999-ICE: Ice\n", CUSTOM);
        assert_eq!(numbers(&with_custom), ["999-ICE"]);
    }

    #[test]
    fn custom_phases_count_their_plan_rows_and_end_at_the_next_entry() {
        let roadmap = "### Phase AUTH: Login\n\n\
                       - [x] AUTH-01-PLAN.md\n- [ ] AUTH-02-PLAN.md\n- [x] OTHER-01-PLAN.md\n\n\
                       ### Phase BILLING: Pay\n\n- [ ] BILLING-01-PLAN.md\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        assert_eq!((phases[0].total_plans, phases[0].completed_plans), (2, 1));
        assert_eq!((phases[1].total_plans, phases[1].completed_plans), (1, 0));
        // A numeric phase counts no custom-stem row.
        let plain = parse_roadmap_phases("### Phase 4: Four\n\n- [x] AUTH-01-PLAN.md\n", CUSTOM);
        assert_eq!(plain[0].total_plans, 0);
    }

    #[test]
    fn custom_ids_in_a_depends_on_line_are_inert_and_numeric_ones_are_kept() {
        let roadmap = "### Phase PRODUCT-BOUNDARY: P\n\n**Depends on**: Nothing\n\n\
                       ### Phase AUTH: A\n\n**Depends on**: Phase PRODUCT-BOUNDARY\n\n\
                       ### Phase BILLING: B\n\n**Depends on**: Phase AUTH, Phase 2\n\n\
                       ### Phase AUTH-2: C\n\n**Depends on**: Phase 2\n\n\
                       ### Phase LATER: D\n\n**Depends on**: Phase AUTH-2\n";
        let phases = parse_roadmap_phases(roadmap, CUSTOM);
        let deps = |id: &str| {
            phases
                .iter()
                .find(|p| p.number == id)
                .unwrap()
                .depends_on
                .clone()
        };
        assert!(deps("AUTH").is_empty(), "M1: a custom id is no dependency");
        assert_eq!(deps("BILLING"), ["2"]);
        assert_eq!(
            deps("LATER"),
            ["AUTH-2"],
            "a code-prefixed ref is kept, as today"
        );
    }

    #[test]
    fn custom_ids_under_a_milestone_heading_join_its_scope() {
        let roadmap = "## v1.0 First\n\n### Phase AUTH: A\n\n### Phase 2: Two\n\n\
                       ## v2.0 Second\n\n### Phase BILLING (Milestone 2): B\n";
        let milestones = roadmap_milestones(roadmap, CUSTOM);
        assert_eq!(
            milestones.len(),
            2,
            "a custom heading's tag is no milestone"
        );
        assert!(milestones[0].scoped_phases.contains(&"AUTH".to_string()));
        assert!(milestones[0].scoped_phases.contains(&"2".to_string()));
        assert_eq!(milestones[1].scoped_phases, ["BILLING"]);
        assert_eq!(milestone_index_of(&milestones, "BILLING"), Some(1));
        // Outside custom naming a custom heading scopes nothing.
        let plain = roadmap_milestones(roadmap, PhaseIdConvention::Legacy);
        assert!(!plain[0].scoped_phases.contains(&"AUTH".to_string()));
    }

    #[test]
    fn a_closed_collapse_reads_custom_phases_as_shipped_history() {
        let roadmap = "<details>\n<summary>v1.0 MVP - SHIPPED 2026-01-01</summary>\n\n\
                       ### Phase OLD: Old\n\n</details>\n\n### Phase NEW: New\n";
        assert_eq!(numbers(&parse_roadmap_phases(roadmap, CUSTOM)), ["NEW"]);
        assert_eq!(numbers(&parse_shipped_phases(roadmap, CUSTOM)), ["OLD"]);
    }

    // ---- bracket ids (ADR-612) ------------------------------------------------

    const BRACKET: PhaseIdConvention = PhaseIdConvention::Bracket;

    /// The pattern strings the Legacy and `M-NN` slots compiled before the
    /// bracket slot existed, written out literally: the bracket work widened the
    /// caches to three slots and must not have moved either of these two.
    #[test]
    fn the_legacy_and_milestone_prefixed_slots_compile_their_original_patterns() {
        const LEGACY_ID: &str = r"(?:[A-Za-z]{1,4}-)?[0-9][0-9.]*[A-Za-z]?(?:\.[0-9]+)*";
        const MP_ID: &str = r"(?:[A-Za-z]{1,4}-)?[0-9]+(?:-[0-9]+)?[0-9.]*[A-Za-z]?(?:\.[0-9]+)*";
        const OPEN_DASH: &str = r"^\x{FEFF}?[ \t]*-[ \t]{1,4}\[([ xX])\][ \t]*";
        const OPEN_ANY: &str = r"^\x{FEFF}?[ \t]*[-*][ \t]{1,4}\[([ xX])\][ \t]*";
        const BOLD: &str = r"(?:\*\*|__)[ \t]*";
        for (convention, id) in [
            (PhaseIdConvention::Legacy, LEGACY_ID),
            (PhaseIdConvention::MilestonePrefixed, MP_ID),
        ] {
            assert_eq!(
                checklist_re(convention).as_str(),
                format!(
                    r"{OPEN_DASH}(~~)?{BOLD}Phase ({id})(?:\s*\([^)]*\))?:\s*(.+?)\*\*(~~)?\s*[-\x{{2014}}]\s*(.*)"
                )
            );
            assert_eq!(
                bold_checkbox_re(convention).as_str(),
                format!(
                    r"{OPEN_ANY}(~~)?{BOLD}Phase ({id})(?:\s*\([^)]*\))?:\s*(.+?)(?:\*\*|__[ \t]*$)(~~)?(.*)$"
                )
            );
            assert_eq!(
                plain_checkbox_re(convention).as_str(),
                format!(r"{OPEN_ANY}(~~)?Phase ({id})(?:\s*\([^)]*\))?:\s+(.+?)\s*$")
            );
            assert_eq!(
                bare_phase_re(convention).as_str(),
                format!(r"^\s*Phase ({id})(?:\s*\([^)]*\))?:\s+(.+?)\s*$")
            );
            assert_eq!(
                phase_heading_re(convention).as_str(),
                format!(
                    r"^ {{0,3}}#{{2,4}}[ \t]+Phase ({id})(?:\s*\([^)]*\))?(?::\s+|\s+(?:--|[-\x{{2013}}\x{{2014}}])\s+)(.+?)\s*$"
                )
            );
        }
    }

    #[test]
    fn a_bracket_heading_is_the_qualified_phase_of_its_intro() {
        // gsd-core's reader intros (`[ID] PP:`, `[ID]PP:`, `[ID] Phase PP:`, a
        // bare `Phase PP:` in the migration window) are phases; the writer-side
        // declaration scans (`Phase [ID] PP:`, `[ID] PP - Name`), a non-canonical
        // milestone or phase width and a letter suffix are not (D-03, C1).
        let roadmap = "## [GSD.02] v2.0\n\n\
            ### [GSD.02] Phase 01: Word form\n\n\
            ### Phase [GSD.02] 02: Word first\n\n\
            ### [gsd.02] 03: Lower\n\n\
            ### [GSD.2] 04: Unpadded milestone\n\n\
            ### Phase 09: Legacy in window\n\n\
            ### [GSD.02] 06 - Dash form\n\n\
            ### [GSD.02] 05.03: Sub\n\n\
            ### [GSD.02]08: Glued\n\n\
            ### [GSD.02] 4: Unpadded phase\n\n\
            ### [GSD.02] 12A: Letter suffix\n\n\
            ### [GSD.02] 07 Words without a colon\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        assert_eq!(
            numbers(&phases),
            ["GSD.02-01", "GSD.02-03", "09", "GSD.02-05.03", "GSD.02-08"]
        );
        assert_eq!(phases[0].name, "Word form");
        // The Legacy and `M-NN` conventions read no bracket phase at all.
        for other in [
            PhaseIdConvention::Legacy,
            PhaseIdConvention::MilestonePrefixed,
        ] {
            assert_eq!(numbers(&parse_roadmap_phases(roadmap, other)), ["09"]);
        }
    }

    #[test]
    fn a_bracket_checklist_row_is_its_phase_s_status() {
        let roadmap = "## [GSD.02] v2.0\n\n\
            - [ ] **[GSD.02] 05: Real work**\n\
            - [x] **[GSD.02] 01: Setup** - the setup\n\
            - [x] [GSD.02] 02: Plain row\n\
            - [ ] **Phase 09: Old numbering**\n\
            - [ ] **[GSD.2] 03: Unpadded**\n\n\
            ### [GSD.02] 05: Real work\n\n**Goal**: g\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        assert_eq!(
            numbers(&phases),
            ["GSD.02-05", "GSD.02-01", "GSD.02-02", "09"]
        );
        let by = |id: &str| phases.iter().find(|p| p.number == id).unwrap();
        assert!(!by("GSD.02-05").completed);
        assert_eq!(by("GSD.02-05").name, "Real work");
        assert!(by("GSD.02-01").completed);
        assert_eq!(by("GSD.02-01").description, "the setup");
        assert!(by("GSD.02-02").completed);
        // A bracket phase and its heading are one phase: the entry merges.
        assert_eq!(phases.iter().filter(|p| p.number == "GSD.02-05").count(), 1);
    }

    #[test]
    fn two_milestones_never_merge_a_shared_bracket_phase_number() {
        let roadmap = "## [GSD.01] v1.0\n\n### [GSD.01] 05: Old\n\n\
                       ## [GSD.02] v2.0\n\n### [GSD.02] 05: New\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        assert_eq!(numbers(&phases), ["GSD.01-05", "GSD.02-05"]);
        assert_eq!(phases[0].name, "Old");
        assert_eq!(phases[1].name, "New");
    }

    #[test]
    fn a_bracket_milestone_section_is_found_by_its_version_heading() {
        let roadmap = "## [GSD.01] v1.0\n\n### [GSD.01] 05: Old\n\n\
                       ## [GSD.02] v2.0\n\n### [GSD.02] 01: Setup\n\n### [GSD.02] 05: New\n\n\
                       ### Phase 09: Legacy\n";
        let milestones = roadmap_milestones(roadmap, BRACKET);
        let labels: Vec<&str> = milestones
            .iter()
            .map(|m| m.label.as_raw_for_logic_only())
            .collect();
        assert_eq!(labels, ["v1.0", "v2.0"]);
        assert_eq!(milestones[0].scoped_phases, ["GSD.01-05"]);
        // A legacy numeric heading in the window scopes by its `phase_key`.
        assert_eq!(milestones[1].scoped_phases, ["GSD.02-01", "GSD.02-05", "9"]);
        assert_eq!(milestone_index_of(&milestones, "GSD.02-05"), Some(1));
        assert_eq!(milestone_index_of(&milestones, "GSD.01-05"), Some(0));
        assert_eq!(milestone_index_of(&milestones, "GSD.03-05"), None);
        // STATE.md's `milestone: v2.0` finds the section by that label.
        assert_eq!(active_milestone_index(&milestones, "v2.0"), Some(1));
    }

    #[test]
    fn a_bracket_goal_is_keyed_by_the_qualified_phase() {
        let roadmap = "## [GSD.01] v1.0\n\n### [GSD.01] 05: Old\n\n**Goal**: old goal\n\n\
                       ## [GSD.02] v2.0\n\n### [GSD.02] 05: New\n\n**Goal**: new goal\n";
        let goals = parse_phase_goals(roadmap, BRACKET);
        assert_eq!(
            goals.get("GSD.01-05").map(|g| g.as_raw_for_logic_only()),
            Some("old goal")
        );
        assert_eq!(
            goals.get("GSD.02-05").map(|g| g.as_raw_for_logic_only()),
            Some("new goal")
        );
        assert_eq!(goals.len(), 2);
    }

    #[test]
    fn a_bracket_phase_section_is_found_by_any_spelling_of_its_key() {
        let roadmap = "## [GSD.01] v1.0\n\n### [GSD.01] 05: Old\n\nold body\n\n\
                       ## [GSD.02] v2.0\n\n### [GSD.02] 05: New\n\nnew body\n";
        for query in ["GSD.02-05", "gsd.02-5"] {
            let section = phase_section(roadmap, query).expect(query);
            assert!(section.starts_with("### [GSD.02] 05: New"), "{query}");
            assert!(section.contains("new body"), "{query}");
        }
        assert!(phase_section(roadmap, "GSD.01-05")
            .unwrap()
            .contains("old body"));
        assert_eq!(phase_section(roadmap, "GSD.03-05"), None);
    }

    // ---- bracket dependencies (RESEARCH M2) ------------------------------------

    /// The dependencies a bracket phase `GSD.02-NN` declares in `value`.
    fn bracket_deps(own: &str, value: &str) -> Vec<String> {
        let roadmap =
            format!("## [GSD.02] v2.0\n\n### [GSD.02] {own}: P\n\n**Depends on**: {value}\n");
        parse_roadmap_phases(&roadmap, BRACKET)
            .into_iter()
            .find(|p| p.number == format!("GSD.02-{own}"))
            .map(|p| p.depends_on)
            .unwrap_or_else(|| panic!("phase {own} not read"))
    }

    #[test]
    fn bracket_dependencies_follow_the_measured_m2_table() {
        for (own, value, expected) in [
            ("05", "[GSD.02] 01", vec!["GSD.02-01"]),
            ("06", "GSD.02-05", vec!["GSD.02-05"]),
            ("07", "Phase 01", vec!["GSD.02-01"]),
            ("08", "05", vec!["GSD.02-05"]),
            ("09", "[GSD.01] 05", vec!["GSD.01-05"]),
            (
                "10",
                "[GSD.02] Phase 01, 05",
                vec!["GSD.02-01", "GSD.02-05"],
            ),
            (
                "11",
                "[GSD.02] 01, [GSD.02] 06",
                vec!["GSD.02-01", "GSD.02-06"],
            ),
            ("12", "None", vec![]),
            ("13", "Nothing (Phase 2 follows)", vec![]),
        ] {
            assert_eq!(bracket_deps(own, value), expected, "phase {own}: {value}");
        }
    }

    #[test]
    fn a_bracket_dependency_drops_self_references_repeats_and_non_canonical_keys() {
        // A self-reference in any spelling, and a repeat of another phase.
        assert_eq!(
            bracket_deps("05", "[GSD.02] 05, Phase 5, GSD.02-05"),
            Vec::<String>::new()
        );
        assert_eq!(
            bracket_deps("06", "[GSD.02] 01, GSD.02-01, Phase 1"),
            ["GSD.02-01"]
        );
        // A letter suffix, a second sub-phase level and a malformed milestone
        // name no bracket phase, so the reader abstains rather than guess.
        for value in ["Phase 12A", "[GSD.02] 05.03.07", "[GSD.2] 01", "GSD.2-5"] {
            assert_eq!(bracket_deps("06", value), Vec::<String>::new(), "{value}");
        }
        // An identity chunk is strict: plan or slug tails and a lowercase code
        // are not plan-less canonical identities.
        for value in ["GSD.02-05-01", "GSD.02-05-real-work", "gsd.02-05"] {
            assert_eq!(bracket_deps("07", value), Vec::<String>::new(), "{value}");
        }
        // Edge punctuation is stripped from an identity chunk.
        assert_eq!(bracket_deps("07", "`GSD.02-05`,"), ["GSD.02-05"]);
        // A token qualified by another milestone keeps it.
        assert_eq!(
            bracket_deps("07", "[GSD.01] Phase 05 and 06"),
            ["GSD.01-05", "GSD.01-06"]
        );
    }

    // ---- bracket readers in full (RESEARCH M4) ---------------------------------

    #[test]
    fn the_measured_m4_heading_table_reads_as_the_oracle_does() {
        let roadmap = "## v2.0 Foundation\n\n\
            ### [GSD.02] Phase 01: Word form\n\n\
            ### Phase [GSD.02] 02: Word first\n\n\
            ### [gsd.02] 03: Lower\n\n\
            ### [GSD.2] 04: Unpadded\n\n\
            ### Phase 09: Legacy in window\n\n\
            ### [GSD.02] 06 - Dash form\n\n\
            ### [GSD.02] 05: Real work\n\n\
            ### [GSD.02] 05.03: Sub\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        assert_eq!(
            numbers(&phases),
            ["GSD.02-01", "GSD.02-03", "09", "GSD.02-05", "GSD.02-05.03"]
        );
    }

    #[test]
    fn bracket_width_boundaries_follow_the_canonical_segment_rule() {
        // Two digits, or three or more with no leading zero, in each segment.
        let read = |heading: &str| -> Vec<String> {
            parse_roadmap_phases(&format!("## v2.0 X\n\n### {heading}\n"), BRACKET)
                .into_iter()
                .map(|p| p.number)
                .collect()
        };
        for (heading, expected) in [
            ("[GSD.99] 01: A", vec!["GSD.99-01"]),
            ("[GSD.100] 01: A", vec!["GSD.100-01"]),
            ("[GSD.02] 100: A", vec!["GSD.02-100"]),
            ("[GSD.02] 99: A", vec!["GSD.02-99"]),
            // A canonical bracket id, but the backlog sentinel: not listed.
            ("[GSD.00] 02: A", vec![]),
        ] {
            assert_eq!(read(heading), expected, "{heading}");
        }
        for malformed in [
            "[GSD.099] 01: A",
            "[GSD.002] 01: A",
            "[GSD.002] 05: A",
            "[GSD.02] 005: A",
            "[GSD.02] 05.3: A",
            "[GSD.02] 5: A",
            "[GSD.02] 05.003: A",
        ] {
            assert_eq!(read(malformed), Vec::<String>::new(), "{malformed}");
        }
        // A 30-digit phase segment is canonical text: read, never parsed.
        let long = format!("[GSD.02] {}: A", "9".repeat(30));
        assert_eq!(read(&long), [format!("GSD.02-{}", "9".repeat(30))]);
    }

    #[test]
    fn bracket_checklist_rows_set_status_in_every_form_gsd_core_writes() {
        let roadmap = "## v2.0 X\n\n\
            - [x] **[GSD.02] 01: Setup**\n\
            - [ ] [GSD.02] Phase 05: X\n\
            - [x] **[GSD.02] Phase 06: Wordy**\n\n\
            ### [GSD.02] 01: Setup\n\n### [GSD.02] 05: X\n\n### [GSD.02] 06: Wordy\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        let done = |id: &str| phases.iter().find(|p| p.number == id).unwrap().completed;
        assert!(done("GSD.02-01"));
        assert!(!done("GSD.02-05"));
        assert!(done("GSD.02-06"));
        assert_eq!(phases.len(), 3, "a heading and its row are one phase");
    }

    #[test]
    fn bracket_sentinels_are_left_out_of_phases_and_progress() {
        let roadmap = "## v2.0 X\n\n\
            ### [GSD.00] 02: Pre\n\n\
            ### [GSD.999] 01: Ice\n\n\
            ### [gsd.999] 07: Ice\n\n\
            ### [GSD.02] 999: Late\n\n\
            ### Phase 999.1: Legacy icebox\n\n\
            ### Phase 0: Legacy zero\n\n\
            ### [GSD.02] 01: Real\n";
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        // `[GSD.02] 999` is tagged milestone 02, so a real phase; a bare `0` is
        // a real phase under bracket; a leading `999` is a sentinel.
        assert_eq!(numbers(&phases), ["GSD.02-999", "0", "GSD.02-01"]);
        // The same ROADMAP under Legacy reads no bracket phase, and `0` is a
        // sentinel there (unchanged).
        assert_eq!(
            numbers(&parse_roadmap_phases(roadmap, PhaseIdConvention::Legacy)),
            Vec::<&str>::new()
        );

        let progress = "## Progress\n\n\
            | Phase | Plans Complete | Status | Completed |\n\
            |-------|----------------|--------|-----------|\n\
            | [GSD.02] 01. Real | 1/1 | Complete | x |\n\
            | [GSD.999] 01. Ice | 0/1 | Not started | |\n\
            | [GSD.00] 02. Pre | 0/1 | Not started | |\n\
            | 999.1 Legacy icebox | 0/1 | Not started | |\n\
            | 0. Zero | 0/1 | Not started | |\n";
        let bracket = roadmap_progress_in(progress, "", BRACKET).unwrap();
        assert_eq!(bracket.total_phases, 2, "the real phase and the bare zero");
        assert_eq!(bracket.completed_phases, 1);
        // Every other convention reads the table exactly as before.
        let legacy = roadmap_progress(progress, "").unwrap();
        assert_eq!(legacy.total_phases, 3);
    }

    #[test]
    fn bracket_prose_reads_the_display_form_and_abstains_on_a_malformed_one() {
        for (text, expected) in [
            ("[GSD.01] 01: Alpha review", Some("GSD.01-01")),
            ("[GSD.02] Phase 05", Some("GSD.02-05")),
            ("Phase 09", Some("09")),
            ("[GSD.02] 05.03: Sub", Some("GSD.02-05.03")),
            ("[GSD.2] 05: Unpadded", None),
            ("[GSD.02] 5: Unpadded", None),
            ("[GSD.02] Foundation", None),
        ] {
            assert_eq!(
                extract_phase_id(text, BRACKET).as_deref(),
                expected,
                "{text}"
            );
        }
        // Legacy and `M-NN` do not read the display form at all.
        assert_eq!(
            extract_phase_id("[GSD.01] 01: Alpha", PhaseIdConvention::Legacy),
            None
        );
    }

    const NAME_ONLY: &str = "# Roadmap\n\n\
        ## [GSD.01] Setup\n\n\
        ### [GSD.01] 05: Old\n\n**Goal**: old goal\n\n\
        ## [GSD.02] Foundation\n\n\
        ### [GSD.02] 01: Real\n\n**Goal**: real goal\n\n\
        ### Phase 12: Window\n\n\
        ## [GSD.02] Foundation (Phase Details)\n\n\
        ### [GSD.02] 05: More\n\n**Goal**: more goal\n\n\
        ## [GSD.03] Next\n\n\
        ### [GSD.03] 01: Later\n";

    #[test]
    fn a_name_only_bracket_milestone_is_found_by_states_major_and_scopes_its_phases() {
        let milestones = roadmap_milestones_in(NAME_ONLY, BRACKET, "v2.0");
        let labels: Vec<&str> = milestones
            .iter()
            .map(|m| m.label.as_raw_for_logic_only())
            .collect();
        assert_eq!(labels, ["Setup", "v2.0 Foundation", "Next"]);
        assert_eq!(milestones[0].scoped_phases, ["GSD.01-05"]);
        // The `(Phase Details)` heading continues the section, and a legacy
        // heading in the window scopes by its key.
        assert_eq!(
            milestones[1].scoped_phases,
            ["GSD.02-01", "12", "GSD.02-05"]
        );
        assert_eq!(milestones[2].scoped_phases, ["GSD.03-01"]);
        assert_eq!(active_milestone_index(&milestones, "v2.0"), Some(1));
        assert_eq!(milestone_index_of(&milestones, "GSD.02-05"), Some(1));
        assert_eq!(milestone_index_of(&milestones, "GSD.01-05"), Some(0));
        // Without STATE's milestone no name-only milestone is the active one.
        let unnamed = roadmap_milestones_in(NAME_ONLY, BRACKET, "");
        assert_eq!(unnamed[1].label.as_raw_for_logic_only(), "Foundation");
        // A milestone STATE names by `vX.Y` heading keeps that heading.
        let versioned =
            "## [GSD.02] v2.0\n\n### [GSD.02] 01: A\n\n## [GSD.03] Next\n\n### [GSD.03] 01: B\n";
        let ms = roadmap_milestones_in(versioned, BRACKET, "v2.0");
        assert_eq!(ms[0].label.as_raw_for_logic_only(), "v2.0");
        assert_eq!(ms[1].label.as_raw_for_logic_only(), "Next");
    }

    #[test]
    fn a_bracket_phase_heading_at_the_milestones_own_level_does_not_end_it() {
        let roadmap = "### [GSD.02] Foundation\n\n### [GSD.02] 01: A\n\n### [GSD.02] 05.03: B\n\n\
                       ### [GSD.03] Later\n\n### [GSD.03] 01: C\n";
        let ms = roadmap_milestones_in(roadmap, BRACKET, "v2.0");
        assert_eq!(ms[0].scoped_phases, ["GSD.02-01", "GSD.02-05.03"]);
        assert_eq!(ms[1].scoped_phases, ["GSD.03-01"]);
    }

    #[test]
    fn a_version_heading_inside_a_bracket_milestone_gives_the_phases_back() {
        let facts = |roadmap: &str| -> Vec<(String, Vec<String>)> {
            roadmap_milestones_in(roadmap, BRACKET, "v2.0")
                .into_iter()
                .map(|m| (m.label.as_raw_for_logic_only().to_string(), m.scoped_phases))
                .collect()
        };
        let entry = |label: &str, phases: &[&str]| {
            (
                label.to_string(),
                phases.iter().map(|p| p.to_string()).collect::<Vec<_>>(),
            )
        };
        // The bracket milestone's own id continues it.
        assert_eq!(
            facts(
                "## [GSD.02] Foundation\n\n### v2.1 Hotfix\n\n\
                 ## [GSD.02] Foundation (Phase Details)\n\n\
                 ### [GSD.02] 05: A\n\n### [GSD.02] 06: B\n"
            ),
            [
                entry("v2.0 Foundation", &["GSD.02-05", "GSD.02-06"]),
                entry("v2.1 Hotfix", &[])
            ]
        );
        // So does an ordinary heading that ends the nested version heading.
        assert_eq!(
            facts(
                "## [GSD.02] Foundation\n\n### v2.1 Hotfix\n\n#### [GSD.02] 07: Fix\n\n\
                 ### Notes\n\n### [GSD.02] 05: A\n"
            ),
            [
                entry("v2.0 Foundation", &["GSD.02-05"]),
                entry("v2.1 Hotfix", &["GSD.02-07"])
            ]
        );
        // A heading of the bracket milestone's own level ends both.
        assert_eq!(
            facts(
                "## [GSD.02] Foundation\n\n### v2.1 Hotfix\n\n## Notes\n\n\
                 ### [GSD.02] 05: A\n"
            ),
            [entry("v2.0 Foundation", &[]), entry("v2.1 Hotfix", &[])]
        );
    }

    #[test]
    fn a_bracket_section_is_found_by_a_bare_token_in_the_active_milestone() {
        let goals = parse_phase_goals(NAME_ONLY, BRACKET);
        assert_eq!(
            goals.get("GSD.02-05").map(|g| g.as_raw_for_logic_only()),
            Some("more goal")
        );
        assert_eq!(
            goals.get("GSD.01-05").map(|g| g.as_raw_for_logic_only()),
            Some("old goal")
        );
        let qualified = phase_section_in(NAME_ONLY, "GSD.02-05", Some("GSD.02")).unwrap();
        let bare = phase_section_in(NAME_ONLY, "05", Some("GSD.02")).unwrap();
        assert!(qualified.starts_with("### [GSD.02] 05: More"));
        assert_eq!(bare, qualified);
        // Without an active milestone a bare token finds nothing; a qualified
        // id of another milestone finds its own.
        assert_eq!(phase_section_in(NAME_ONLY, "05", None), None);
        assert!(phase_section_in(NAME_ONLY, "GSD.01-05", Some("GSD.02"))
            .unwrap()
            .contains("old goal"));
    }

    #[test]
    fn non_bracket_conventions_keep_their_dependency_grammar() {
        let roadmap = "### Phase 8: P\n\n**Depends on**: Phase 3, Phase 4\n";
        for convention in [
            PhaseIdConvention::Legacy,
            PhaseIdConvention::MilestonePrefixed,
        ] {
            let phases = parse_roadmap_phases(roadmap, convention);
            assert_eq!(phases[0].depends_on, ["3", "4"]);
        }
        // Under bracket a legacy numeric phase (the migration window) keeps its
        // legacy tokens as written: it has no milestone to qualify them with.
        let phases = parse_roadmap_phases(roadmap, BRACKET);
        assert_eq!(phases[0].depends_on, ["3", "4"]);
    }
}
