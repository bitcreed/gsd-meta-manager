use serde::{Deserialize, Serialize};

/// The latest gsd-core release PUBLISHED ON NPM at or below
/// [`GSD_CORE_SYNCED_COMMIT`] — MEASURED rather than remembered.
///
/// **It is the conformance-oracle pin.** `scripts/install-conformance-oracle.sh`
/// greps this declaration and npm-installs `@opengsd/gsd-core@<this>` — in the
/// publish job (`.github/workflows/release.yml`) and in
/// `./scripts/pre-tag-check.sh --container`. It can only name a version that is
/// on npm, so it lags [`GSD_CORE_SYNCED_TREE_VERSION`] whenever a sync targets
/// an unpublished, untagged tree. Here the target is a published tag, so all three
/// constants name the same release.
///
/// **What a future syncer does with the trio.** gsd-core adds config keys every
/// release, and a key this build does not model is a key the Defaults tab
/// cannot show. Before 260916-vqw it was also a key the SAVE path deleted, and
/// the drift was silent in both directions because nothing in the tree recorded
/// where the last sync stopped. These constants are the machine-readable half of
/// that record; `docs/GSD-CORE-SYNC.md` is the human-readable half and carries
/// the per-key inventory to diff against.
///
/// Re-measure all three, never hand-edit, when syncing — against a REF, because
/// the local checkout's working-tree HEAD is not necessarily the sync target:
///
/// ```text
/// CORE=~/projects/oss/gsd-core REF=v1.26.0
/// git -C "$CORE" describe --tags --always "$REF"   # -> GSD_CORE_SYNCED_COMMIT
/// git -C "$CORE" show "$REF:package.json"          # -> GSD_CORE_SYNCED_TREE_VERSION
/// npm view @opengsd/gsd-core version               # -> GSD_CORE_SYNCED_VERSION
/// ```
pub const GSD_CORE_SYNCED_VERSION: &str = "1.26.0";

/// The exact gsd-core revision this build's config surface was synced
/// against, as `git describe --tags --always` spells it.
///
/// The `v1.26.0` release tag, full sha
/// `c155d2a20a4fab25fece28eb36655259b918cd8d`. Because the target is a tag, the
/// describe is the bare tag name and contains [`GSD_CORE_SYNCED_VERSION`]. A
/// future sync to an untagged tree past the last published release gets a
/// `vX.Y.Z-N-g<sha>` describe that names the older tag — still containing the
/// oracle pin, which is what `the_gsd_core_sync_baseline_is_recorded` checks.
pub const GSD_CORE_SYNCED_COMMIT: &str = "v1.26.0";

/// The `package.json` version of the gsd-core tree at
/// [`GSD_CORE_SYNCED_COMMIT`], measured with `git -C "$CORE" show
/// "$REF:package.json"` (quick task 260926-j0a, inferred I-2).
///
/// It is the CEILING of the in-sync range the installed-GSD comparison uses
/// ([`crate::state_reader::gsd_install::relation_to_synced`]);
/// [`GSD_CORE_SYNCED_VERSION`] is the floor. README.md's `**GSD
/// compatibility:**` paragraph must name it —
/// `the_readme_compatibility_note_names_the_synced_baseline` fails otherwise.
///
/// Named so that the declaration regex `scripts/install-conformance-oracle.sh`
/// greps for [`GSD_CORE_SYNCED_VERSION`] cannot match it: that grep must keep
/// matching exactly one line, the oracle pin.
pub const GSD_CORE_SYNCED_TREE_VERSION: &str = "1.26.0";

/// Every key of a parsed block that this build has no typed field for.
///
/// The Config tab shows them as `Not modelled` rows, and a value that is saved as a
/// whole (`parallelization`) keeps the members this build does not know. A save must
/// not write a null the file did not carry either, because gsd-core lets a null in
/// `defaults.json` replace its own default when it creates a project: every `Option`
/// field of a section needs `skip_serializing_if`. A new section needs a row in the
/// test `a_section_serializes_only_the_keys_that_are_set`.
///
/// `#[serde(flatten)]` removes the CONSUMED keys before filling the map, so a
/// typed field can never also appear here and the serialised output cannot
/// carry a duplicate. It is also why no struct in this file may use
/// `deny_unknown_fields`: the two attributes are incompatible.
pub type ExtraKeys = serde_json::Map<String, serde_json::Value>;

/// The value of one gsd-core search-provider slot (`brave_search`,
/// `firecrawl`, `exa_search`, `tavily_search`, `ref_search`, `perplexity`,
/// `jina`, `serply_search`, `keenable_search`) — upstream types each
/// `string | boolean | null`.
///
/// - `Key(s)` — the provider's API KEY itself. SECRET.
/// - `Flag(b)` — the legacy sentinel overriding auto-detection from the
///   `<X>_API_KEY` env var or `~/.gsd/<x>_api_key` file.
/// - JSON `null` / absent — `None` on the enclosing `Option`.
///
/// **The bug this fixes (T-jnf-05).** These slots were `Option<bool>`, so a
/// project that stored its key the documented way made the WHOLE
/// `config.json` a parse failure: no Defaults rows, no save — and the serde
/// error, which quotes the offending value, went to the log.
///
/// `Flag` is listed first so an untagged JSON boolean can never become a key.
/// A number or object in a slot is still a whole-file parse failure (INFERRED
/// I-5, the accepted gtk I-5 divergence); the untagged-enum error names no
/// value.
///
/// **`Debug` is written by hand** (T-jnf-04) so `Key` prints as
/// `Key(<redacted>)`: `GsdConfig` derives `Debug`, and a derived one would
/// print the key wherever a config is debug-formatted.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ApiKeySetting {
    Flag(bool),
    Key(String),
}

impl std::fmt::Debug for ApiKeySetting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // `write!`, not `debug_tuple(..)` + its terminal call:
            // tests/spawn_seam_guard.rs rejects that call name anywhere in src/.
            ApiKeySetting::Flag(b) => write!(f, "Flag({b})"),
            ApiKeySetting::Key(_) => f.write_str("Key(<redacted>)"),
        }
    }
}

/// The documented OBJECT form of `parallelization`
/// (`docs/CONFIGURATION.md:996-1006` at gsd-core v1.24.0): `enabled` plus five
/// members that no gsd-core v1.24.0 code reads (`plan_level`, `task_level`,
/// `skip_checkpoints`, `max_concurrent_agents`, `min_plans_for_parallel`; they
/// appear only in `gsd-core/templates/config.json`). Quick task 261201-89l.
///
/// Never `deny_unknown_fields`: members this build does not know land in
/// `extra` and are written back (see [`ExtraKeys`]).
#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq)]
pub struct ParallelizationConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_level: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_level: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_checkpoints: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent_agents: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_plans_for_parallel: Option<u32>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// The value of the top-level `parallelization` key, which gsd-core v1.24.0
/// types as "a boolean, or an object whose `enabled` field holds it"
/// (`src/config-loader.cts:229-230`, the `CONFIG_KEY_ALIASES` entry at `:253`;
/// resolution at `:1217-1222`: a boolean is the value, an object with an
/// `enabled` key yields that member unvalidated, anything else yields the
/// built-in default `true`). Quick task 261201-89l, I-89l-1, I-89l-4.
///
/// **The bug this fixes.** The field was `Option<bool>`, so a file carrying the
/// object form (gsd-core's older config template still ships it) failed
/// [`parse_gsd_config`] as a whole: no Config rows, no save.
///
/// - `Flag(b)`: the shorthand `config-new-project` and `config-set
///   parallelization <bool>` write.
/// - `Block(..)`: the object form.
/// - `Malformed(value)`: any other non-null shape (a number, a string, an array,
///   an object whose known member has the wrong type), kept verbatim so a save
///   round-trips it. Upstream `config-set` stores such values (it has no
///   `parallelization` value check), so unlike a hand-edit-only shape this one
///   can come from gsd-core itself.
///
/// `Flag` is first so a JSON boolean is never captured by the catch-all. JSON
/// `null` is `None` one level up. This build's [`NULL_BARRIER_SECTIONS`]
/// excludes the key (`CONTEXT.md:416`: its flat spelling is a legitimate
/// boolean, so it is outside the #5096 null barrier).
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum ParallelizationSetting {
    Flag(bool),
    Block(ParallelizationConfig),
    Malformed(serde_json::Value),
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct GsdConfig {
    #[serde(
        default,
        deserialize_with = "text_or_null",
        skip_serializing_if = "String::is_empty"
    )]
    pub mode: String,
    #[serde(
        default,
        deserialize_with = "text_or_null",
        skip_serializing_if = "String::is_empty"
    )]
    pub granularity: String,
    #[serde(
        default,
        deserialize_with = "text_or_null",
        skip_serializing_if = "String::is_empty"
    )]
    pub model_profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_docs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallelization: Option<ParallelizationSetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_gitignored: Option<bool>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brave_search: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firecrawl: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exa_search: Option<ApiKeySetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_naming: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git: Option<GitConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<WorkflowConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hooks: Option<HooksConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intel: Option<IntelConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphify: Option<GraphifyConfig>,
    // --- GSD 1.4–1.8 additions ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_orchestration: Option<ClaudeOrchestrationConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statusline: Option<StatuslineConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic_routing: Option<DynamicRoutingConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_job: Option<ExternalJobConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<CapabilitiesConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_id_convention: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_md_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_repos: Option<serde_json::Value>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<FeaturesConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gates: Option<GatesConfig>,
    /// gsd-core's NAMESPACED spellings of three keys this build also models at
    /// the top level (`commit_docs`, `search_gitignored`, `sub_repos`).
    ///
    /// **Both are modelled on purpose.** They are distinct JSON paths, a real
    /// project may carry either, and collapsing them would make the Defaults
    /// tab show a value the file does not contain at the path it claims.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning: Option<PlanningConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_review: Option<PlanReviewConfig>,
    // --- gsd-core re-sync at 1.15.0 (quick task 260926-gtk) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner: Option<PlannerConfig>,
    // --- top-level key promotion (quick task 260926-jnf) ---
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tavily_search: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_search: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perplexity: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    /// gsd-core treats an unset `jina` as available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jina: Option<ApiKeySetting>,
    // --- gsd-core v1.24.0 (#4942, quick task 261130-mh5) ---
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    /// gsd-core auto-detects it from `SERPLY_API_KEY` or
    /// `$GSD_HOME/.gsd/serply_api_key` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serply_search: Option<ApiKeySetting>,
    /// A search-provider slot — see [`ApiKeySetting`]. May hold an API key.
    /// gsd-core auto-detects it from `KEENABLE_API_KEY` or
    /// `$GSD_HOME/.gsd/keenable_api_key` when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keenable_search: Option<ApiKeySetting>,
    // --- gsd-core v1.25.0 (#7005, quick task 261212-fpx) ---
    /// The keyless WebRouter research provider toggle; off until true. It holds
    /// no API key, so it is NOT an [`ApiKeySetting`] and not secret (I-fpx-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webrouter_search: Option<bool>,
    /// gsd-core's OWN runtime selector (`claude`, `codex`, or any string).
    ///
    /// **This manager does not read it (ID-2).** The manager's own legacy
    /// per-project `runtime` key (`crate::config`'s `RUNTIME_KEY`) is kept in the
    /// registry's `extra` map and written back unchanged, and selects nothing: the
    /// launcher runs Claude only, so a project whose GSD config says `codex` is
    /// launched the same way. Typed here only so the Defaults tab can show and
    /// edit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// gsd-core's execution-context preset: `dev`, `research` or `review`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_profile: Option<String>,
    /// A map of agent type to the array of skill entries that agent gets
    /// (`{"gsd-planner": ["skills/x"]}`); gsd-core's default is `{}`.
    /// Surfaced read-only, like the other shape-varying values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_skills: Option<serde_json::Value>,
    // --- gsd-core v1.16.0 delta (quick task 261012-jqb) ---
    // --- promoted from pass-through (quick task 261201-89m) ---
    /// gsd-core's `refactor` block (the refactor-trigger capability). Typed
    /// BEFORE `audit`, which stays the last typed field (I-89m-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refactor: Option<RefactorConfig>,
    /// gsd-core's `security` block; only `injection_blocking` is documented at
    /// v1.24.0 (I-89m-9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<SecurityConfig>,
    // --- gsd-core v1.25.0 (#7026, quick task 261212-fpx) ---
    /// gsd-core's `autopause` block (the autopause capability), typed BEFORE
    /// `audit`. NOT in [`NULL_BARRIER_SECTIONS`]: upstream's loader has no
    /// barrier for it (I-fpx-3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopause: Option<AutopauseConfig>,
    /// The LAST typed field, directly before `extra` (INFERRED I-3): a file
    /// that already carried an `audit` block — until now emitted at the end
    /// through the top-level pass-through map — keeps it near the end on save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<AuditConfig>,
    /// The top-level sections, among [`NULL_BARRIER_SECTIONS`], that the parsed
    /// text carried as an explicit JSON `null`. gsd-core v1.23.0 (#5096,
    /// `BLOCKED_SECTION_PROJECTIONS` in `src/config-loader.cts`) reads such a
    /// null as an inheritance barrier. Filled by [`parse_gsd_config`].
    #[serde(skip)]
    pub null_barrier_sections: Vec<String>,
    /// The dotted paths the parsed text carried as an explicit JSON `null`:
    /// every top-level key, and `<key>.<field>` inside a top-level object.
    /// gsd-core v1.24.0's `_deepMergeConfig` (`src/config-loader.cts:363-380`)
    /// lets a project `null` replace the global value at that path and below,
    /// and `_getConfigValue` (`:116-127`) returns a present `null`. So the
    /// Project view shows no global value there. An edit that takes a path out
    /// makes [`plan_config_set`](crate::state_reader::config_set::plan_config_set)
    /// unset it, and so does the plan for the global defaults.
    #[serde(skip)]
    pub explicit_nulls: Vec<String>,
    /// Top-level gsd-core keys this build does not model — see [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

impl GsdConfig {
    /// The `parallelization` boolean gsd-core v1.24.0's loader resolves
    /// (`src/config-loader.cts:1217-1222`): a boolean is the value, an object
    /// holding `enabled` yields it. `None` for an absent key, a block without
    /// `enabled` and a malformed value (the loader would then use its built-in
    /// default `true`; the Config row shows that as the unset default).
    pub fn parallelization_enabled(&self) -> Option<bool> {
        match self.parallelization.as_ref()? {
            ParallelizationSetting::Flag(b) => Some(*b),
            ParallelizationSetting::Block(block) => block.enabled,
            ParallelizationSetting::Malformed(_) => None,
        }
    }

    /// The ONE writer for the `parallelization` shorthand and
    /// `parallelization.enabled`, which are one setting in two spellings
    /// (I-89l-1): it keeps the file's own shape. Absent or a boolean stays a
    /// boolean; an object changes only its `enabled`. `None` clears: a boolean
    /// key is removed, an object loses only `enabled`. A malformed value is
    /// never touched: returns `false`.
    pub fn set_parallelization_enabled(&mut self, value: Option<bool>) -> bool {
        match (&mut self.parallelization, value) {
            (Some(ParallelizationSetting::Malformed(_)), _) => false,
            (Some(ParallelizationSetting::Block(block)), v) => {
                block.enabled = v;
                true
            }
            (slot, Some(b)) => {
                *slot = Some(ParallelizationSetting::Flag(b));
                true
            }
            (slot, None) => {
                *slot = None;
                true
            }
        }
    }

    /// The object form for editing one member. Absent becomes an empty block, a
    /// boolean `b` becomes a block with `enabled: b` (lossless: the shorthand
    /// is the member it abbreviates, I-89l-2). `None` for a malformed value.
    pub fn parallelization_block_mut(&mut self) -> Option<&mut ParallelizationConfig> {
        let setting = self
            .parallelization
            .get_or_insert_with(|| ParallelizationSetting::Block(ParallelizationConfig::default()));
        if let ParallelizationSetting::Flag(b) = *setting {
            *setting = ParallelizationSetting::Block(ParallelizationConfig {
                enabled: Some(b),
                ..ParallelizationConfig::default()
            });
        }
        match setting {
            ParallelizationSetting::Block(block) => Some(block),
            _ => None,
        }
    }
}

/// The top-level sections gsd-core v1.23.0 reads as an inheritance barrier
/// when present but not an object (#5096, quick task 261124-fox).
pub const NULL_BARRIER_SECTIONS: &[&str] = &["workflow", "git", "planning", "planner", "review"];

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct FeaturesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_learnings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_partner: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `gates` block.
///
/// gsd-core >= 1.16.0 reads exactly three gates, and each only under mode
/// `interactive` (yolo auto-approves all of them). The six it removed in
/// ded8b6259 (#4974) — `confirm_breakdown`, `confirm_phases`, `confirm_plan`,
/// `confirm_project`, `confirm_roadmap`, `issues_review` — were never read by
/// any workflow, are rejected by its `config-set`, and are no longer typed
/// here: a pre-1.16.0 file that still carries them keeps them through
/// [`Self::extra`] on save, like any other unmodelled key.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct GatesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_transition: Option<bool>,
    /// Added to gsd-core's schema by ded8b6259 (#4974, first tag v1.16.0);
    /// read by complete-milestone.md, and only under mode `interactive`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_milestone_scope: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execute_next_plan: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct PlanningConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chunked_parallel: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_docs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_strict: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_gitignored: Option<bool>,
    /// A list of sub-repo paths — surfaced read-only, like the top-level
    /// `sub_repos` it namespaces.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_repos: Option<serde_json::Value>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct PlanReviewConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_grounding: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_grounding_authority: Option<String>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `planner` block, added at 1.15.0 (#4570 / PR #4585) with one
/// documented key, `stall_detection_enabled` (default `true`).
///
/// **All three documented planner keys are typed** since quick task
/// 261103-f5i. gsd-core 1.20.0 (#3923) exposes `stall_threshold_minutes` and
/// `stall_detect_interval_minutes` in `/gsd-config --advanced` (Planning
/// Tuning) as whole minutes, minimum 1, defaulting to 10 and 5 (gsd-core
/// src/config.cts). That reverses quick task 260926-gtk's INFERRED I-3
/// ("runtime tuning knobs, pass-through") [inferred — audit]. Both keys were
/// introduced at v1.10.0 (067a4d1c6, #2650), so that is their `since`. A
/// non-integer hand edit of either is a whole-file parse failure, the same
/// accepted divergence as I-5 below (I-4 of 261103-f5i).
///
/// **A deliberate divergence from gsd-core (INFERRED I-5, accepted).** gsd-core
/// treats a non-boolean `stall_detection_enabled` (string, number, null) as
/// `true` — only a real JSON boolean overrides the default. The typed
/// `Option<bool>` here instead makes such a hand edit a whole-file parse
/// failure, exactly like every other typed key in this file. gsd-core's own
/// `config-set` always writes a real boolean, so only a hand edit can produce
/// the case, and a failed parse draws no Defaults rows and therefore cannot
/// save over (and lose) the file.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct PlannerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_detection_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_threshold_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_detect_interval_minutes: Option<u32>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `audit` block, with one documented key, `enabled` (off by
/// default; the trail is `.planning/.gsd-trace.jsonl`).
///
/// af464656e (#4975, first tag v1.16.0) made the key EFFECTIVE: it registered
/// it in the schema and wired the live dispatch seams to read it. Upstream is
/// strict — only a real JSON `true` enables the trail (the string `"true"`
/// leaves it off) — and `GSD_AUDIT=1` enables it independently; neither turns
/// the other off.
///
/// **A deliberate divergence from gsd-core (INFERRED I-2, accepted).** gsd-core
/// treats a non-boolean `enabled` as off. The typed `Option<bool>` here instead
/// makes such a hand edit a whole-file parse failure, exactly like
/// [`PlannerConfig`]'s INFERRED I-5. gsd-core's own `config-set` accepts
/// booleans only, so only a hand edit can produce the case, and a failed parse
/// draws no Defaults rows and therefore cannot save over (and lose) the file.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct AuditConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `refactor` block: the complexity-triggered refactor hook, an
/// opt-in capability whose activation key is `trigger_enabled`
/// (`capabilities/refactor-trigger/capability.json:20-41`, CONFIGURATION.md:955-958
/// at v1.24.0; read by `src/refactor-trigger-command-router.cts:306-308`).
///
/// The two numeric members are [`serde_json::Number`]s because upstream's own
/// `config-set` stores 1.5 and -3 (I-89m-2); the booleans are `Option<bool>`,
/// the accepted divergence of [`AuditConfig`]: a non-boolean hand edit fails the
/// whole parse (T-89m-02). Introduced at v1.11.0 (b901d1e06, #1953 / #3261),
/// not upstream's prose "v1.10.0".
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct RefactorConfig {
    /// Activates the capability; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_enabled: Option<bool>,
    /// Absolute per-function complexity above which a proposal is surfaced
    /// (strictly greater, as in ESLint's `complexity` rule); default 15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity_threshold: Option<serde_json::Number>,
    /// Complexity growth since the function's anchor that surfaces a proposal
    /// even below the absolute threshold; default 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity_jump_delta: Option<serde_json::Number>,
    /// Records an untriaged proposal as an open deviation in the broken-windows
    /// ledger; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_strict: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `security` block. `injection_blocking` (boolean, default false;
/// CONFIGURATION.md:1183 at v1.24.0) lets the read-injection scanner hook halt
/// the agent on a HIGH-confidence detection instead of only logging it; read
/// from the project file by `hooks/gsd-read-injection-scanner.js:347`
/// (`cfg.security?.injection_blocking === true`) and unable to block on Kimi.
/// Introduced at v1.6.0 (a63684c22).
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct SecurityConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub injection_blocking: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's `autopause` block: asks a session near its context limit to pause
/// and hand off. Capability-registered by `capabilities/autopause/capability.json`
/// (#7026, PR #7035; claude-only, activation key `autopause.enabled`) and read by
/// `hooks/lib/autopause-shared.js` `autopauseConfig`.
///
/// The three numbers are [`serde_json::Number`]s because upstream's own
/// `config-set` stores 1.5 and 500 (the capability type is `number`, no range
/// check; I-fpx-3). **The four `*_command` keys are honored only from the user
/// defaults file (`$GSD_HOME/.gsd/defaults.json`) and `GSD_AUTOPAUSE_<KEY>`**;
/// the reader ignores a project's value.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct AutopauseConfig {
    /// Master switch; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Percent of the context window used (1..100) at which the Stop hook asks
    /// for a pause; unset means 100 minus `hooks.context_critical_threshold`,
    /// else 75.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_used_pct: Option<serde_json::Number>,
    /// Minutes (1..1440) before the same session is asked again; default 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_interval_minutes: Option<serde_json::Number>,
    /// Minutes (1..1440) a pending resume record stays claimable; default 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_ttl_minutes: Option<serde_json::Number>,
    /// Shell command that can veto a pause. Global only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard_command: Option<String>,
    /// Command that types `/clear` into the session. Global only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_command: Option<String>,
    /// Command run after the resume hook claims a handoff. Global only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim_command: Option<String>,
    /// Command whose output is appended to the resume context. Global only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_command: Option<String>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ClaudeOrchestrationConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_agent_sdk_version: Option<String>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct StatuslineConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_context_tokens: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_git: Option<bool>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_last_command: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_state_freshness: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct DynamicRoutingConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_escalation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_escalations: Option<u32>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalate_on_failure: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ReviewConfig {
    /// Shape varies (count or list) — mirror the `quick_branch_template` precedent.
    ///
    /// `skip_serializing_if` since quick task 261201-89m (I-89m-14): without it
    /// a review block that lacks the key wrote an invented nested `null` into
    /// `$GSD_HOME/.gsd/defaults.json` on a Global-scope save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_instances: Option<serde_json::Value>,
    // --- flat review.* keys promoted (quick task 261201-89m) ---
    /// `review.default_reviewers`: `string[] | null`, default null (all
    /// detected reviewers); the default subset for a no-flag `/gsd-review`
    /// (gsd-core v1.24.0 CONFIGURATION.md:1220). A list, so surfaced read-only
    /// (I-89m-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reviewers: Option<serde_json::Value>,
    /// `review.max_prompt_tokens`:`number | null`, default null (gsd-core
    /// v1.24.0 CONFIGURATION.md:1221). A lane whose prompt exceeds its cap is
    /// refused, not trimmed; 0 turns the cap off for every lane that inherits
    /// it. A [`serde_json::Number`], not a `u32`, because upstream's own
    /// `config-set` stores -1 and 1.5 (I-89m-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prompt_tokens: Option<serde_json::Number>,
    /// `review.max_prompt_tokens_per_reviewer`: an object keyed by reviewer
    /// slug, default `{}`; -1 = unset (inherit the global cap), 0 = no cap for
    /// that lane (CONFIGURATION.md:1222). Surfaced read-only (I-89m-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prompt_tokens_per_reviewer: Option<serde_json::Value>,
    /// `review.parallel_lanes`: boolean, default false (CONFIGURATION.md:1224).
    /// Dispatches independent reviewer lanes concurrently in one `/gsd-review`
    /// pass instead of one after another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_lanes: Option<bool>,
    /// `review.ollama_host`: base URL of the Ollama server, default
    /// `http://localhost:11434` (CONFIGURATION.md:1225). The review prompt is
    /// SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ollama_host: Option<String>,
    /// `review.lm_studio_host`: base URL of the LM Studio server, default
    /// `http://localhost:1234` (CONFIGURATION.md:1226). The review prompt is
    /// SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lm_studio_host: Option<String>,
    /// `review.llama_cpp_host`: base URL of the `llama-server`, default
    /// `http://localhost:8080` (CONFIGURATION.md:1227). The review prompt is
    /// SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llama_cpp_host: Option<String>,
    /// See [`ExtraKeys`]. This block carries gsd-core's templated families
    /// `review.models.<cli>`, `review.effort.<slug>`,
    /// `review.context_window_tokens.<slug>` and `review.timeouts.<slug>`,
    /// which get no typed row by design (ID-3; quick task 261201-89m).
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// The fraction of a lane's context window a derived prompt cap allows
/// (`CONTEXT_WINDOW_HEADROOM`, gsd-core v1.24.0
/// `src/review-lane-invocation.cts:466`).
pub const REVIEW_CONTEXT_WINDOW_HEADROOM: f64 = 0.65;

/// The ten first-party prompt-fed review lanes and the context window each
/// declares (`contextWindowTokens` in `capabilities/<dir>/capability.json` at
/// gsd-core v1.24.0: claude :162, codex :160, kimi-code :149, qwen :142;
/// antigravity :146, cursor :153, llama_cpp :39, lm_studio :39, ollama :39 and
/// opencode :178 declare none), in slug order. `coderabbit` has no prompt
/// channel and never a cap, so it is not listed. Overlay and third-party lanes
/// are not modelled (I-89m-5); the oracle test in
/// `tests/config_set_roundtrip.rs` pins this replica against upstream's
/// `review-lane plan`.
pub const REVIEW_LANE_DECLARED_WINDOWS: &[(&str, Option<u64>)] = &[
    ("antigravity", None),
    ("claude", Some(200_000)),
    ("codex", Some(272_000)),
    ("cursor", None),
    ("kimi-code", Some(262_144)),
    ("llama_cpp", None),
    ("lm_studio", None),
    ("ollama", None),
    ("opencode", None),
    ("qwen", Some(131_072)),
];

/// The derived prompt cap of every lane that has one, in slug order: the
/// `context-window` rung of upstream's `resolveLaneCap`
/// (`src/review-lane-invocation.cts:496-532`).
///
/// A `review.context_window_tokens.<slug>` of exactly 0 removes the lane's cap,
/// a positive finite number replaces its declared window, and anything else
/// (negative, string, null) falls back to the declared window. The cap is
/// `floor(window * 0.65)`. The global and per-reviewer rungs are not applied
/// here; see [`review_effective_global_cap`].
pub fn review_lane_window_caps(review: Option<&ReviewConfig>) -> Vec<(&'static str, u64)> {
    let overrides = review.and_then(|r| r.extra.get("context_window_tokens"));
    let mut caps = Vec::new();
    for (slug, declared) in REVIEW_LANE_DECLARED_WINDOWS {
        let window = match overrides
            .and_then(|o| o.get(*slug))
            .and_then(|v| v.as_f64())
        {
            Some(0.0) => None,
            Some(n) if n.is_finite() && n > 0.0 => Some(n),
            _ => declared.map(|w| w as f64),
        };
        if let Some(w) = window {
            caps.push((*slug, (w * REVIEW_CONTEXT_WINDOW_HEADROOM).floor() as u64));
        }
    }
    caps
}

/// The global prompt cap every lane without its own inherits, with the key it
/// came from: the flat top-level `max_prompt_tokens` when it is a finite
/// number, else `review.max_prompt_tokens`, else none.
///
/// The flat key WINS because upstream's `CONFIG_KEY_ALIASES`
/// (`src/config-loader.cts:252`) applies it over the nested value (I-89m-4),
/// although `config-set` itself refuses the flat spelling.
pub fn review_effective_global_cap(
    config: &GsdConfig,
) -> Option<(serde_json::Number, &'static str)> {
    if let Some(serde_json::Value::Number(n)) = config.extra.get("max_prompt_tokens") {
        return Some((n.clone(), "max_prompt_tokens"));
    }
    config
        .review
        .as_ref()
        .and_then(|r| r.max_prompt_tokens.clone())
        .map(|n| (n, "review.max_prompt_tokens"))
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ExternalJobConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit_timeout_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_timeout_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_dir: Option<String>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// The value of `capabilities.strict_known_registries`, which upstream types
/// `array | null` (CONFIGURATION.md:1035): a list of hosts third-party
/// capabilities may be installed from, where `null` permits any source and an
/// empty list (`[]`) blocks every external install (quick 261019-guw).
///
/// **The bug this fixes.** The slot was `Option<bool>`. Toggling it wrote a
/// bool, which gsd-core treats as a malformed policy and fails closed on
/// (refusing every external install), and a real array made
/// [`parse_gsd_config`] fail, so the whole Defaults tab went dark.
///
/// - `Hosts(v)` — upstream's allowlist; `[]` is lockdown.
/// - `Malformed(value)` — any other non-null shape (for example a bool written
///   by a pre-fix build), preserved verbatim so a save round-trips it instead
///   of making `config.json` unreadable. gsd-core fails closed on these.
///
/// `Hosts` is listed first so an untagged JSON array of strings is never
/// captured by the catch-all. JSON `null` and an absent key are told apart one
/// level up, by the `Option<Option<_>>` on the field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RegistryAllowlist {
    Hosts(Vec<String>),
    Malformed(serde_json::Value),
}

/// Text whose JSON `null` reads as empty, which is how [`GsdConfig`] holds an absent key.
fn text_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Option::<String>::deserialize(d).map(Option::unwrap_or_default)
}

/// Wrap ANY present value, JSON `null` included, in `Some`, so that with
/// `#[serde(default)]` an absent key is `None`, `null` is `Some(None)` and a
/// value is `Some(Some(..))`.
fn some_even_if_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct CapabilitiesConfig {
    /// Tri-state: absent (`None`), explicit `null` (`Some(None)`), or a value.
    /// Read-only in the TUI; see [`RegistryAllowlist`].
    #[serde(
        default,
        deserialize_with = "some_even_if_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub strict_known_registries: Option<Option<RegistryAllowlist>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct GitConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branching_strategy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_branch_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone_branch_template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quick_branch_template: Option<serde_json::Value>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_tag: Option<bool>,
    // --- gsd-core v1.25.0 (#5231, quick task 261212-fpx) ---
    /// Milliseconds each SDK git commit that runs hooks may take before it is
    /// killed. Upstream's `config-set` accepts integers 1..3600000; a
    /// hand-edited out-of-range or fractional value is kept as written (upstream
    /// falls back to 30000 with a warning), hence a [`serde_json::Number`]
    /// (I-fpx-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_timeout_ms: Option<serde_json::Number>,
    /// gsd-core v1.19.0 (#5706, quick task 261027-184): `single` (default) or
    /// `per_repo`. Stored verbatim; gsd-core reads any other value as `single`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_tagging: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_default_branch_commits: Option<bool>,
    /// A list of branch names — surfaced read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_branches: Option<serde_json::Value>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct WorkflowConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_check: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verifier: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nyquist_validation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_advance: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_repair: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_repair_budget: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_phase: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_safety_gate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub research_before_questions: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discuss_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_discuss: Option<bool>,
    #[serde(
        rename = "_auto_chain_active",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_chain_active: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_worktrees: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_mapper: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_integration_phase: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tdd_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review_depth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_review: Option<bool>,
    // --- GSD 1.8 gates ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_coverage_gate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows_enforce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specless_probe_fallback: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assumption_delta: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_gate_timeout: Option<u32>,
    /// When the build and test gate runs after a wave: `always` or `on_merge`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_merge_gate: Option<String>,
    // --- GSD 1.4–1.6 gates ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_guard_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_drift_precheck: Option<bool>,
    /// Shape varies (e.g. int `2` or string `"L2"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_asvs_level: Option<serde_json::Value>,
    /// Shape varies (string or array).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_block_on: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mvp_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_chunked: Option<bool>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    // Every key below was documented by gsd-core and modelled NOWHERE by this
    // build; `docs/GSD-CORE-SYNC.md` records the per-key introduction version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_content: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hint_routing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_prune_state: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_command: Option<String>,
    /// Shape varies (a list of `{ paths, depth }` rules) — surfaced read-only,
    /// the `security_block_on` precedent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review_depth_overrides: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review_point: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_coverage_gate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_drift_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_drift_precheck: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_ai_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_ai_execution: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_ai_timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub human_verify_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_plan_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_dom_uat: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_discuss_passes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_bounce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_bounce_passes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_bounce_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_review_convergence: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_planning_gaps: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security_enforcement: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_zone_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_skip_hooks: Option<bool>,
    // --- gsd-core re-sync at 1.15.0 (quick task 260926-gtk) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_interaction_capture: Option<bool>,
    // --- gsd-core v1.22.0 (#6302, quick task 261119-ikn) ---
    /// Opt-in gate for dispatching a plan that declares `executor_runtime:` to
    /// another runtime's CLI. Registered by gsd-core v1.22.0 (#6302); since
    /// v1.23.0 `dispatch-isolation` reads it (#6303, quick task 261124-fox).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_runtime_execution: Option<bool>,
    // --- gsd-core v1.23.0 (#3858, quick task 261124-fox) ---
    /// Opt-in agent-driven deep verification of the deep-verify capability: a
    /// behavior-verifier step before UAT on UI phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_verify: Option<bool>,
    /// Widens `deep_verify` from UI phases to every phase; does nothing
    /// without `deep_verify`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_verify_all_phases: Option<bool>,
    // --- gsd-core v1.24.0 (#4795, quick task 261130-mh5) ---
    /// Opt-in advisor-prefilter capability: before the verify and ship review
    /// gates, consult the session advisor once. Sends the transcript to the
    /// advisor model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisor_prefilter: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct HooksConfig {
    /// `skip_serializing_if` since quick task 261201-89m (I-89m-14): without it
    /// a hooks block that lacks the key wrote an invented nested `null` on a
    /// Global-scope save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_warnings: Option<bool>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_guard: Option<bool>,
    /// `hooks.community`: enables the three opt-in community hooks (the STATE.md
    /// head at session start, the Conventional Commit check on a commit and a
    /// phase-boundary reminder); boolean, default false, read raw from the
    /// project file by the hook scripts (quick task 261201-89m; introduced at
    /// v1.5.0, f11462e58).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_warning_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_critical_threshold: Option<u32>,
    // --- gsd-core v1.21.0 (#4432, quick task 261113-fi0) ---
    /// Repo-relative paths of committed files the secret-read guard lets
    /// agents read. A list, so surfaced read-only (mirrors
    /// [`GitConfig::protected_branches`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_read_exempt: Option<serde_json::Value>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct IntelConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct GraphifyConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_timeout: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph_path: Option<String>,
    // --- gsd-core re-sync at 1.14.0 (quick task 260916-vqw) ---
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    /// See [`ExtraKeys`].
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// Parse GSD's .planning/config.json content.
/// Returns None on invalid JSON or missing content.
pub fn parse_gsd_config(content: &str) -> Option<GsdConfig> {
    parse_or_summary(content).ok()
}

/// [`parse_gsd_config`] with the [`parse_error_summary`] of text that does not parse.
fn parse_or_summary(content: &str) -> Result<GsdConfig, String> {
    match serde_json::from_str::<GsdConfig>(content) {
        Ok(mut config) => {
            // The typed parse is kept for its line/column-bearing error; the
            // value parse only runs on text that already parsed, to record the
            // explicit null barriers (#5096) that `Option` cannot tell from an
            // absent key.
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(content) {
                config.null_barrier_sections = NULL_BARRIER_SECTIONS
                    .iter()
                    .filter(|name| map.get(**name).is_some_and(serde_json::Value::is_null))
                    .map(|name| (*name).to_string())
                    .collect();
                // Display-only record of every explicit null, two levels deep
                // (the depth of every typed global-layer row; I-aoy-4).
                for (key, value) in &map {
                    match value {
                        serde_json::Value::Null => config.explicit_nulls.push(key.clone()),
                        serde_json::Value::Object(inner) => config.explicit_nulls.extend(
                            inner
                                .iter()
                                .filter(|(_, v)| v.is_null())
                                .map(|(field, _)| format!("{key}.{field}")),
                        ),
                        _ => {}
                    }
                }
            }
            Ok(config)
        }
        Err(e) => {
            // T-jnf-03 (quick task 260926-jnf): NEVER the serde Display — it
            // quotes the offending value (`invalid type: string "sk-…"`), and
            // that value can be an API key. Category and position only.
            let summary = parse_error_summary(&e);
            tracing::warn!("Failed to parse config.json: {summary}");
            Err(summary)
        }
    }
}

/// A value-free description of a config parse error: the serde error
/// CATEGORY plus line and column, built only from `classify()`, `line()` and
/// `column()` — never from the error's `Display`, which quotes the offending
/// value (T-jnf-03).
pub fn parse_error_summary(e: &serde_json::Error) -> String {
    use serde_json::error::Category;
    let category = match e.classify() {
        Category::Io => "I/O error",
        Category::Syntax => "syntax error",
        Category::Data => "data error (a value of the wrong type or shape)",
        Category::Eof => "unexpected end of input",
    };
    format!("{category} at line {}, column {}", e.line(), e.column())
}

/// A config as pretty-printed JSON, for tests: a save sends gsd-tools only what changed.
///
/// It holds no key the parsed file did not carry. The nulls of
/// [`GsdConfig::null_barrier_sections`] are in it while their section is unset; the
/// output is then sorted by key, else it has the struct order.
#[cfg(test)]
pub(crate) fn serialize_gsd_config(config: &GsdConfig) -> Result<String, serde_json::Error> {
    if config.null_barrier_sections.is_empty() {
        return serde_json::to_string_pretty(config);
    }
    let mut value = serde_json::to_value(config)?;
    if let serde_json::Value::Object(map) = &mut value {
        for name in &config.null_barrier_sections {
            map.entry(name.clone()).or_insert(serde_json::Value::Null);
        }
    }
    serde_json::to_string_pretty(&value)
}

/// The 26 top-level names gsd-core's `GLOBAL_DEFAULTS_RESOLUTION_KEYS`
/// (`src/config-loader.cts:622` at v1.26.0) merges per key from
/// `$GSD_HOME/.gsd/defaults.json` beneath a project config. A global
/// `parallelization` that is neither a boolean nor an object is no setting
/// there (`isUnreadGlobalDefault`).
const GLOBAL_DEFAULTS_RESOLUTION_KEYS: &[&str] = &[
    "model_profile",
    "commit_docs",
    "research",
    "plan_checker",
    "verifier",
    "nyquist_validation",
    "post_planning_gaps",
    "research_before_questions",
    "parallelization",
    "text_mode",
    "resolve_model_ids",
    "context_window",
    "subagent_timeout",
    "model_overrides",
    "models",
    "granularity",
    "granularities",
    "planning",
    "dynamic_routing",
    "effort",
    "fast_mode",
    "agent_skills",
    "response_language",
    "runtime",
    "model_profile_overrides",
    "model_policy",
];

/// gsd-core's `CONFIG_KEY_ALIASES` as `(flat key, section, field)`: the flat
/// spelling and the nested one the loader also reads for the same setting.
const CONFIG_KEY_ALIASES: &[(&str, &str, &str)] = &[
    ("commit_docs", "planning", "commit_docs"),
    ("search_gitignored", "planning", "search_gitignored"),
    ("sub_repos", "planning", "sub_repos"),
    ("pr_strict", "planning", "pr_strict"),
    ("branching_strategy", "git", "branching_strategy"),
    ("base_branch", "git", "base_branch"),
    ("phase_branch_template", "git", "phase_branch_template"),
    (
        "milestone_branch_template",
        "git",
        "milestone_branch_template",
    ),
    ("quick_branch_template", "git", "quick_branch_template"),
    ("research", "workflow", "research"),
    ("plan_checker", "workflow", "plan_check"),
    ("verifier", "workflow", "verifier"),
    ("nyquist_validation", "workflow", "nyquist_validation"),
    ("post_planning_gaps", "workflow", "post_planning_gaps"),
    ("mvp_mode", "workflow", "mvp_mode"),
    ("text_mode", "workflow", "text_mode"),
    ("auto_advance", "workflow", "auto_advance"),
    ("_auto_chain_active", "workflow", "_auto_chain_active"),
    ("subagent_timeout", "workflow", "subagent_timeout"),
    ("max_prompt_tokens", "review", "max_prompt_tokens"),
    ("parallelization", "parallelization", "enabled"),
];

/// The one global key that has no alias entry but is also read nested.
const NESTED_ONLY_GLOBAL_KEYS: &[(&str, &str, &str)] = &[(
    "research_before_questions",
    "workflow",
    "research_before_questions",
)];

/// Does gsd-core v1.23.0 merge this dotted config key from
/// `$GSD_HOME/.gsd/defaults.json` beneath a project that leaves it unset?
///
/// A faithful port of upstream's `honorsGlobalDefaults` (`src/config-loader.cts`;
/// gsd-core #4071 / #6030, PR #6540; quick task 261124-fox): `runtime` is the
/// installer's identity stamp and never fills in; a top-level name in
/// `GLOBAL_DEFAULTS_RESOLUTION_KEYS` other than the `planning` section is true
/// for itself and every path under it; a `<section>.<field>` path is true when
/// it is the nested spelling of an aliased key that is in that table. Everything
/// else, the whole `git.*` namespace included, is project-scoped.
pub fn gsd_core_honors_global_default(dotted: &str) -> bool {
    let top = dotted.split('.').next().unwrap_or(dotted);
    if top == "runtime" {
        return false;
    }
    if top != "planning" && GLOBAL_DEFAULTS_RESOLUTION_KEYS.contains(&top) {
        return true;
    }
    CONFIG_KEY_ALIASES
        .iter()
        .chain(NESTED_ONLY_GLOBAL_KEYS)
        .any(|(key, section, field)| {
            GLOBAL_DEFAULTS_RESOLUTION_KEYS.contains(key)
                && dotted.len() == section.len() + 1 + field.len()
                && dotted.starts_with(section)
                && dotted[section.len()..].starts_with('.')
                && dotted.ends_with(field)
        })
}

/// Is this dotted pass-through path one of the families gsd-core v1.24.0's
/// loader merges whole from `$GSD_HOME/.gsd/defaults.json` beneath a project?
///
/// `_globalDefaultsLayer` (`src/config-loader.cts:583-605`) copies every
/// UNALIASED key of `GLOBAL_DEFAULTS_RESOLUTION_KEYS` (`effort`,
/// `model_overrides`, `models`, `granularities`, `fast_mode`, `dynamic_routing`,
/// `model_profile_overrides`, `model_policy`, ...) as a whole family, and
/// `_underGlobalDefaults` deep-merges it beneath the project (`:703-710`). So
/// the first segment must be a top-level table name other than `planning`
/// (a section, not a family) and `runtime`, and must not be the flat spelling
/// of an aliased key (`plan_checker`, `research`, `parallelization`, ...) or a
/// nested-only one (`research_before_questions`): the loader restates those
/// under their nested section, which is the typed row's business. A path that
/// only [`gsd_core_honors_global_default`] accepts through its nested spelling
/// (`planning.commit_docs`, `workflow.plan_check`) is therefore refused too.
/// Quick task 261201-89j.
pub fn gsd_core_merges_global_family(dotted: &str) -> bool {
    let top = dotted.split('.').next().unwrap_or(dotted);
    gsd_core_honors_global_default(dotted)
        && top != "planning"
        && GLOBAL_DEFAULTS_RESOLUTION_KEYS.contains(&top)
        && !CONFIG_KEY_ALIASES.iter().any(|(flat, _, _)| *flat == top)
        && !NESTED_ONLY_GLOBAL_KEYS
            .iter()
            .any(|(flat, _, _)| *flat == top)
}

/// What gsd-core v1.24.0's `_deepMergeConfig` (`src/config-loader.cts:363-380`,
/// applied as `_underGlobalDefaults`, `:703-710`) keeps of the `global` value
/// beneath the `project` value at the same path.
///
/// The project's object wins member by member, recursively: a project scalar,
/// array or `null` replaces the global member of that name, and arrays never
/// concatenate. `Some` only when the project value is a JSON object and at
/// least one global member survives; global `null` members are left out, as no
/// consumer reads them differently from an absent one (I-aoy-2).
///
/// A global array beneath a project object is read as its index members
/// (`"0"`, `"1"`, ...), which is what `_deepMergeConfig`'s `{ ...base }` yields
/// for an array base (`src/config-loader.cts:363-380`); the same holds at every
/// recursion step, because the loader recurses with `base[key] ?? {}`. A global
/// string, number or boolean is never spread (`typeof base !== 'object'`).
/// Quick task 261201-nhf, I-nhf-1.
///
/// Accepted divergence (I-aoy-3, I-nhf-2): upstream's skip of the project keys
/// `__proto__`, `constructor` and `prototype` is not ported. Recursion depth is
/// bounded by serde_json's parse recursion limit. Quick task 261201-aoy.
pub fn global_members_beneath(
    global: &serde_json::Value,
    project: &serde_json::Value,
) -> Option<serde_json::Value> {
    let serde_json::Value::Object(p) = project else {
        return None;
    };
    let members: Vec<(String, &serde_json::Value)> = match global {
        serde_json::Value::Object(g) => g.iter().map(|(k, v)| (k.clone(), v)).collect(),
        serde_json::Value::Array(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => return None,
    };
    let mut kept = serde_json::Map::new();
    for (key, g_member) in members {
        if g_member.is_null() {
            continue;
        }
        match p.get(&key) {
            None => {
                kept.insert(key, g_member.clone());
            }
            Some(p_member)
                if p_member.is_object() && (g_member.is_object() || g_member.is_array()) =>
            {
                if let Some(inner) = global_members_beneath(g_member, p_member) {
                    kept.insert(key, inner);
                }
            }
            Some(_) => {}
        }
    }
    (!kept.is_empty()).then_some(serde_json::Value::Object(kept))
}

/// Name of the environment variable that roots GSD's own store. Production
/// code and tests reference this one literal.
pub const GSD_HOME_ENV: &str = "GSD_HOME";

/// Resolve the absolute path to the user-level GSD defaults file,
/// `$GSD_HOME/.gsd/defaults.json`.
///
/// The GSD home is decided by [`resolve_gsd_home_from`]; this is the single
/// env-reading wrapper over it. Returns None when neither `GSD_HOME` nor `HOME`
/// is usable, and the defaults file is then not loaded. The semantics live in
/// [`user_defaults_path_from`], which tests drive without touching the process
/// environment.
pub fn user_defaults_path() -> Option<std::path::PathBuf> {
    user_defaults_path_from(
        std::env::var_os(GSD_HOME_ENV).as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The one GSD-home rule, shared by [`user_defaults_path`] and
/// `launcher::host_dirs::HostDirs::resolve` (quick 261113-epo, I-1).
///
/// Mirrors gsd-core's own rule, `process.env.GSD_HOME || os.homedir()`
/// (gsd-core `src/runtime-homes.cts` `resolveGsdHome`, v1.18.0, #5017;
/// upstream's `fallbackHome` parameter defaults to `os.homedir()`, and since
/// v1.18.0 the config loader and every other defaults-store reader and writer
/// call that one function): a non-empty `GSD_HOME` roots the store; an unset or
/// empty `GSD_HOME` falls back to `home`.
///
/// An empty `gsd_home` is treated as unset, matching JS `||`. Any other value
/// is used verbatim, with no trimming and no relative-path normalization,
/// because upstream joins whatever it gets, and normalizing would make the TUI
/// and gsd-core disagree about which file is live. The `home` fallback keeps
/// the pre-GSD_HOME semantics exactly (`$HOME` only; upstream's passwd lookup
/// when HOME is unset is a known, out-of-scope divergence). None when neither
/// is usable.
pub fn resolve_gsd_home_from(
    gsd_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    gsd_home
        .filter(|g| !g.is_empty())
        .or(home)
        .map(std::path::PathBuf::from)
}

/// Pure resolver behind [`user_defaults_path`]: the GSD home from
/// [`resolve_gsd_home_from`], then `.gsd/defaults.json`.
fn user_defaults_path_from(
    gsd_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    let mut p = resolve_gsd_home_from(gsd_home, home)?;
    p.push(".gsd");
    p.push("defaults.json");
    Some(p)
}

/// The largest config file [`read_bounded`] accepts.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const CONFIG_READ_CAP: u64 = 4 * 1024 * 1024;

/// Read the config file at `path`, which anything running in a project may have
/// planted: `O_NONBLOCK`, so that a FIFO without a writer cannot hang the open, a
/// regular-file check on the open handle, and no more than `cap` bytes. A link is
/// followed: a user can keep the file elsewhere.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn read_bounded(path: &std::path::Path, cap: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    let flags = i32::try_from(rustix::fs::OFlags::NONBLOCK.bits())
        .map_err(|_| Error::new(ErrorKind::InvalidInput, "open flags"))?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(path)?;
    if !file.metadata()?.file_type().is_file() {
        return Err(Error::new(ErrorKind::InvalidData, "not a regular file"));
    }
    let mut raw = Vec::new();
    file.take(cap + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > cap {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "file larger than the read cap",
        ));
    }
    Ok(raw)
}

/// Read one of the two files behind the Config tab: a project's
/// `.planning/config.json` or the global defaults file.
///
/// `Ok(None)` only for a file that does not exist. A file that is there and cannot be
/// used gives the reason, which reads on from the file's name: `cannot be read: ..` or
/// `does not parse: ..`. It holds our own words, a position and the operating system's
/// error text, never a value from the file, which can hold API keys.
pub fn load_config_file(path: &std::path::Path) -> Result<Option<GsdConfig>, String> {
    match super::disk_status::read_text_file(path) {
        Ok(content) => parse_or_summary(&content)
            .map(Some)
            .map_err(|summary| format!("does not parse: {summary}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("cannot be read: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn read_bounded_reads_a_regular_file_up_to_the_cap_and_nothing_else() {
        use std::io::ErrorKind;
        let td = tempfile::TempDir::new().expect("temp dir");
        let file = td.path().join("defaults.json");
        std::fs::write(&file, "12345").unwrap();
        assert_eq!(read_bounded(&file, 5).unwrap(), b"12345");
        let link = td.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(read_bounded(&link, 5).unwrap(), b"12345");

        let kind = |path: &std::path::Path, cap| read_bounded(path, cap).unwrap_err().kind();
        assert_eq!(kind(&file, 4), ErrorKind::InvalidData);
        assert_eq!(kind(td.path(), 5), ErrorKind::InvalidData);
        assert_eq!(kind(&td.path().join("none"), 5), ErrorKind::NotFound);
    }

    // Linux-only: the FIFO helper needs mknodat, which macOS does not expose.
    #[cfg(target_os = "linux")]
    #[test]
    fn read_bounded_does_not_wait_for_the_writer_of_a_fifo() {
        let td = tempfile::TempDir::new().expect("temp dir");
        let fifo = td.path().join("fifo");
        let mode = rustix::fs::Mode::from_raw_mode(0o600);
        let kind = rustix::fs::FileType::Fifo;
        rustix::fs::mknodat(rustix::fs::CWD, &fifo, kind, mode, 0).expect("mkfifo");
        let refused = read_bounded(&fifo, 5).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn load_config_file_tells_absent_parsed_and_unusable_apart() {
        let td = tempfile::TempDir::new().expect("temp dir");
        let path = td.path().join("defaults.json");
        assert!(matches!(load_config_file(&path), Ok(None)));
        std::fs::write(&path, r#"{"mode":"yolo"}"#).unwrap();
        let config = load_config_file(&path).unwrap().expect("a present file");
        assert_eq!(config.mode, "yolo");
        std::fs::write(&path, "{\n  \"mode\": \"yolo\",\n}\n").unwrap();
        let reason = load_config_file(&path).unwrap_err();
        assert!(
            reason.contains("does not parse: syntax error at line 3"),
            "{reason}"
        );
        let reason = load_config_file(td.path()).unwrap_err();
        assert!(reason.starts_with("cannot be read"), "{reason}");
    }

    #[test]
    fn the_reason_for_an_unusable_config_carries_no_value() {
        let td = tempfile::TempDir::new().expect("temp dir");
        let path = td.path().join("config.json");
        for text in [
            r#"{"brave_search":{"key":"sk-SECRET"}}"#,
            r#"{"brave_search":["sk-SECRET"]}"#,
            r#"{"workflow":{"research":"sk-SECRET"}}"#,
        ] {
            std::fs::write(&path, text).unwrap();
            let reason = load_config_file(&path).unwrap_err();
            assert!(reason.starts_with("does not parse: data error"), "{reason}");
            assert!(!reason.contains("SECRET"), "{reason}");
        }
    }

    fn os(s: &str) -> Option<&std::ffi::OsStr> {
        Some(std::ffi::OsStr::new(s))
    }

    #[test]
    fn resolve_gsd_home_from_is_gsd_cores_rule() {
        let p = |s: &str| Some(std::path::PathBuf::from(s));
        assert_eq!(resolve_gsd_home_from(os("/g"), os("/h")), p("/g"));
        assert_eq!(resolve_gsd_home_from(os(""), os("/h")), p("/h"));
        assert_eq!(resolve_gsd_home_from(None, os("/h")), p("/h"));
        // Used verbatim, as gsd-core does: no normalization of a relative value.
        assert_eq!(resolve_gsd_home_from(os("rel/dir"), os("/h")), p("rel/dir"));
        assert_eq!(resolve_gsd_home_from(None, None), None);
        assert_eq!(resolve_gsd_home_from(os(""), None), None);
    }

    #[test]
    fn gsd_home_wins_over_home_for_the_global_defaults_path() {
        let want = Some(std::path::PathBuf::from("/g/.gsd/defaults.json"));
        assert_eq!(user_defaults_path_from(os("/g"), os("/h")), want);
        assert_eq!(user_defaults_path_from(os("/g"), None), want);
    }

    #[test]
    fn an_unset_or_empty_gsd_home_falls_back_to_home() {
        let want = Some(std::path::PathBuf::from("/h/.gsd/defaults.json"));
        assert_eq!(user_defaults_path_from(None, os("/h")), want);
        assert_eq!(user_defaults_path_from(os(""), os("/h")), want);
    }

    #[test]
    fn no_usable_root_means_no_global_defaults_path() {
        assert_eq!(user_defaults_path_from(None, None), None);
        assert_eq!(user_defaults_path_from(os(""), None), None);
    }

    #[test]
    fn test_parse_gsd_config() {
        let content = r#"{"mode": "yolo", "granularity": "coarse"}"#;
        let config = parse_gsd_config(content).unwrap();
        assert_eq!(config.mode, "yolo");
        assert_eq!(config.granularity, "coarse");
    }

    #[test]
    fn test_parse_gsd_config_invalid_json() {
        assert!(parse_gsd_config("not json").is_none());
    }

    #[test]
    fn test_parse_gsd_config_missing_fields() {
        let config = parse_gsd_config("{}").unwrap();
        assert_eq!(config.mode, "");
    }

    /// One hand-written `null` must not cost the reader the rest of the file.
    #[test]
    fn a_null_text_key_reads_as_absent_and_keeps_the_rest() {
        let config = parse_gsd_config(
            r#"{"mode":null,"granularity":null,"model_profile":null,"commit_docs":true}"#,
        )
        .expect("the file parses");
        assert_eq!(config.mode, "");
        assert_eq!(config.granularity, "");
        assert_eq!(config.model_profile, "");
        assert_eq!(config.commit_docs, Some(true));
        // Another JSON type is still no text.
        assert!(parse_gsd_config(r#"{"mode":5}"#).is_none());
    }

    #[test]
    fn test_parse_full_config_roundtrip() {
        let content = r#"{
            "mode": "yolo",
            "granularity": "coarse",
            "model_profile": "quality",
            "commit_docs": true,
            "parallelization": false,
            "search_gitignored": true,
            "brave_search": false,
            "firecrawl": false,
            "exa_search": false,
            "project_code": "TST",
            "phase_naming": "auto",
            "response_language": "en",
            "git": {
                "branching_strategy": "phase",
                "base_branch": "main",
                "phase_branch_template": "phase-{number}",
                "milestone_branch_template": null,
                "quick_branch_template": "quick-{id}"
            },
            "workflow": {
                "research": true,
                "plan_check": true,
                "verifier": true,
                "nyquist_validation": false,
                "auto_advance": false,
                "node_repair": true,
                "node_repair_budget": 3,
                "ui_phase": false,
                "ui_safety_gate": false,
                "text_mode": false,
                "research_before_questions": true,
                "discuss_mode": "discuss",
                "skip_discuss": false,
                "_auto_chain_active": false,
                "use_worktrees": true,
                "subagent_timeout": 300
            },
            "hooks": {
                "context_warnings": true
            }
        }"#;
        let config = parse_gsd_config(content).unwrap();
        assert_eq!(config.mode, "yolo");
        assert_eq!(config.model_profile, "quality");
        assert_eq!(config.commit_docs, Some(true));
        assert_eq!(config.project_code, Some("TST".to_string()));
        assert_eq!(config.brave_search, Some(ApiKeySetting::Flag(false)));

        let git = config.git.as_ref().unwrap();
        assert_eq!(git.branching_strategy, Some("phase".to_string()));
        assert_eq!(git.base_branch, Some("main".to_string()));

        let wf = config.workflow.as_ref().unwrap();
        assert_eq!(wf.research, Some(true));
        assert_eq!(wf.node_repair_budget, Some(3));
        assert_eq!(wf.discuss_mode, Some("discuss".to_string()));
        assert_eq!(wf.use_worktrees, Some(true));
        assert_eq!(wf.subagent_timeout, Some(300));

        let hooks = config.hooks.as_ref().unwrap();
        assert_eq!(hooks.context_warnings, Some(true));

        // Round-trip: serialize and re-parse
        let serialized = serialize_gsd_config(&config).unwrap();
        let reparsed = parse_gsd_config(&serialized).unwrap();
        assert_eq!(reparsed.mode, "yolo");
        assert_eq!(reparsed.model_profile, "quality");
        assert_eq!(
            reparsed.workflow.as_ref().unwrap().node_repair_budget,
            Some(3)
        );
    }

    #[test]
    fn test_parse_new_toplevel_blocks() {
        let content = r#"{
            "claude_orchestration": {
                "enabled": true,
                "execution_backend": "claude-agent-sdk",
                "min_agent_sdk_version": "0.1.0"
            },
            "statusline": {
                "show_context_tokens": true,
                "state_format": "compact",
                "show_git": false
            },
            "dynamic_routing": {
                "provider_escalation": true,
                "max_escalations": 2
            },
            "review": {
                "reviewer_instances": 3
            },
            "external_job": {
                "submit_timeout_ms": 60000,
                "poll_timeout_ms": 5000,
                "artifact_dir": ".planning/jobs"
            },
            "capabilities": {
                "strict_known_registries": ["github.com", "npm"],
                "auto_update": false
            },
            "phase_id_convention": "zero-padded",
            "claude_md_path": "./CLAUDE.md",
            "sub_repos": ["backend", "frontend"]
        }"#;
        let config = parse_gsd_config(content).unwrap();

        let co = config.claude_orchestration.as_ref().unwrap();
        assert_eq!(co.enabled, Some(true));
        assert_eq!(co.execution_backend, Some("claude-agent-sdk".to_string()));
        assert_eq!(co.min_agent_sdk_version, Some("0.1.0".to_string()));

        let sl = config.statusline.as_ref().unwrap();
        assert_eq!(sl.show_context_tokens, Some(true));
        assert_eq!(sl.state_format, Some("compact".to_string()));
        assert_eq!(sl.show_git, Some(false));

        let dr = config.dynamic_routing.as_ref().unwrap();
        assert_eq!(dr.provider_escalation, Some(true));
        assert_eq!(dr.max_escalations, Some(2));

        let rv = config.review.as_ref().unwrap();
        assert_eq!(rv.reviewer_instances, Some(serde_json::Value::from(3)));

        let ej = config.external_job.as_ref().unwrap();
        assert_eq!(ej.submit_timeout_ms, Some(60000));
        assert_eq!(ej.poll_timeout_ms, Some(5000));
        assert_eq!(ej.artifact_dir, Some(".planning/jobs".to_string()));

        let cap = config.capabilities.as_ref().unwrap();
        assert_eq!(
            cap.strict_known_registries,
            Some(Some(RegistryAllowlist::Hosts(vec![
                "github.com".to_string(),
                "npm".to_string()
            ])))
        );
        assert_eq!(cap.auto_update, Some(false));

        assert_eq!(config.phase_id_convention, Some("zero-padded".to_string()));
        assert_eq!(config.claude_md_path, Some("./CLAUDE.md".to_string()));
        assert!(config.sub_repos.as_ref().unwrap().is_array());
    }

    // --- quick 261019-guw: capabilities.strict_known_registries is array|null ---

    fn registries(raw: &str) -> Option<Option<RegistryAllowlist>> {
        parse_gsd_config(raw)
            .expect("the config parses")
            .capabilities
            .expect("a capabilities block")
            .strict_known_registries
    }

    fn hosts(h: &[&str]) -> Option<Option<RegistryAllowlist>> {
        Some(Some(RegistryAllowlist::Hosts(
            h.iter().map(|s| s.to_string()).collect(),
        )))
    }

    #[test]
    fn strict_known_registries_array_parses() {
        assert_eq!(
            registries(r#"{"capabilities":{"strict_known_registries":["github.com","npm"]}}"#),
            hosts(&["github.com", "npm"])
        );
        assert_eq!(
            registries(r#"{"capabilities":{"strict_known_registries":[]}}"#),
            hosts(&[])
        );
    }

    #[test]
    fn strict_known_registries_null_parses_and_saves_as_null() {
        let raw = r#"{"capabilities":{"strict_known_registries":null}}"#;
        assert_eq!(registries(raw), Some(None), "null is not absent");
        let out = serialize_gsd_config(&parse_gsd_config(raw).unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v["capabilities"].get("strict_known_registries"),
            Some(&serde_json::Value::Null),
            "{out}"
        );
        assert_eq!(registries(&out), Some(None));
    }

    #[test]
    fn strict_known_registries_absent_stays_absent_on_save() {
        let raw = r#"{"capabilities":{"auto_update":true}}"#;
        assert_eq!(registries(raw), None);
        let out = serialize_gsd_config(&parse_gsd_config(raw).unwrap()).unwrap();
        assert!(!out.contains("strict_known_registries"), "{out}");
    }

    #[test]
    fn strict_known_registries_save_preserves_the_array() {
        for want in [&["b.example", "a.example", "npm"][..], &[][..]] {
            let raw =
                serde_json::json!({"capabilities": {"strict_known_registries": want}}).to_string();
            let out = serialize_gsd_config(&parse_gsd_config(&raw).unwrap()).unwrap();
            assert_eq!(registries(&out), hosts(want), "{out}");
        }
    }

    #[test]
    fn strict_known_registries_legacy_bool_does_not_fail_the_whole_config() {
        for (raw_value, as_json) in [
            ("true", serde_json::json!(true)),
            ("[1,\"a\"]", serde_json::json!([1, "a"])),
        ] {
            let raw = format!(
                r#"{{"mode":"yolo","capabilities":{{"strict_known_registries":{raw_value}}}}}"#
            );
            let config = parse_gsd_config(&raw).expect("an odd value must not sink the config");
            assert_eq!(config.mode, "yolo");
            assert_eq!(
                config
                    .capabilities
                    .as_ref()
                    .unwrap()
                    .strict_known_registries,
                Some(Some(RegistryAllowlist::Malformed(as_json.clone())))
            );
            let out = serialize_gsd_config(&config).unwrap();
            let v: serde_json::Value = serde_json::from_str(&out).unwrap();
            assert_eq!(
                v["capabilities"]["strict_known_registries"], as_json,
                "round-trips verbatim: {out}"
            );
        }
    }

    #[test]
    fn test_new_toplevel_blocks_default_none() {
        let config = parse_gsd_config("{}").unwrap();
        assert!(config.claude_orchestration.is_none());
        assert!(config.statusline.is_none());
        assert!(config.dynamic_routing.is_none());
        assert!(config.review.is_none());
        assert!(config.external_job.is_none());
        assert!(config.capabilities.is_none());
        assert!(config.phase_id_convention.is_none());
        assert!(config.claude_md_path.is_none());
        assert!(config.sub_repos.is_none());
    }

    #[test]
    fn test_parse_new_workflow_gates_and_graph_path_roundtrip() {
        let content = r#"{
            "workflow": {
                "api_coverage_gate": true,
                "windows_enforce": false,
                "specless_probe_fallback": true,
                "assumption_delta": false,
                "test_gate_timeout": 120,
                "context_guard_mode": "strict",
                "plan_drift_precheck": true,
                "security_asvs_level": "L2",
                "security_block_on": ["high", "critical"],
                "mvp_mode": true,
                "code_review_command": "/gsd:code-review",
                "plan_chunked": false
            },
            "graphify": {
                "enabled": true,
                "graph_path": ".planning/graphs"
            }
        }"#;
        let config = parse_gsd_config(content).unwrap();
        let wf = config.workflow.as_ref().unwrap();
        assert_eq!(wf.api_coverage_gate, Some(true));
        assert_eq!(wf.windows_enforce, Some(false));
        assert_eq!(wf.specless_probe_fallback, Some(true));
        assert_eq!(wf.assumption_delta, Some(false));
        assert_eq!(wf.test_gate_timeout, Some(120));
        assert_eq!(wf.context_guard_mode, Some("strict".to_string()));
        assert_eq!(wf.plan_drift_precheck, Some(true));
        assert_eq!(wf.security_asvs_level, Some(serde_json::Value::from("L2")));
        assert!(wf.security_block_on.as_ref().unwrap().is_array());
        assert_eq!(wf.mvp_mode, Some(true));
        assert_eq!(wf.code_review_command, Some("/gsd:code-review".to_string()));
        assert_eq!(wf.plan_chunked, Some(false));

        let gf = config.graphify.as_ref().unwrap();
        assert_eq!(gf.graph_path, Some(".planning/graphs".to_string()));

        // Round-trip: serialize, re-parse, values survive
        let serialized = serialize_gsd_config(&config).unwrap();
        let reparsed = parse_gsd_config(&serialized).unwrap();
        let rwf = reparsed.workflow.as_ref().unwrap();
        assert_eq!(rwf.api_coverage_gate, Some(true));
        assert_eq!(rwf.test_gate_timeout, Some(120));
        assert_eq!(rwf.security_asvs_level, Some(serde_json::Value::from("L2")));
        assert_eq!(rwf.mvp_mode, Some(true));
        assert_eq!(
            reparsed.graphify.as_ref().unwrap().graph_path,
            Some(".planning/graphs".to_string())
        );
    }

    #[test]
    fn test_new_workflow_gates_default_none() {
        let config = parse_gsd_config("{}").unwrap();
        assert!(config.workflow.is_none());
        // A workflow block present but without the new keys leaves them None.
        let config2 = parse_gsd_config(r#"{"workflow": {"research": true}}"#).unwrap();
        let wf = config2.workflow.as_ref().unwrap();
        assert!(wf.api_coverage_gate.is_none());
        assert!(wf.windows_enforce.is_none());
        assert!(wf.specless_probe_fallback.is_none());
        assert!(wf.assumption_delta.is_none());
        assert!(wf.test_gate_timeout.is_none());
        assert!(wf.context_guard_mode.is_none());
        assert!(wf.plan_drift_precheck.is_none());
        assert!(wf.security_asvs_level.is_none());
        assert!(wf.security_block_on.is_none());
        assert!(wf.mvp_mode.is_none());
        assert!(wf.code_review_command.is_none());
        assert!(wf.plan_chunked.is_none());
        // graphify graph_path also None when absent
        let config3 = parse_gsd_config(r#"{"graphify": {"enabled": true}}"#).unwrap();
        assert!(config3.graphify.as_ref().unwrap().graph_path.is_none());
    }

    // ── Unknown-key preservation (quick task 260916-vqw, T-VQW-02) ────────

    fn saved_value(text: &str) -> serde_json::Value {
        let config = parse_gsd_config(text).expect("parses");
        serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap()
    }

    /// gsd-core v1.23.0 (#5096) reads a top-level `null` section as an
    /// inheritance barrier, so a save must never invent a blank key.
    #[test]
    fn a_save_never_invents_a_null_or_empty_top_level_key() {
        let keys = |text: &str| -> Vec<String> {
            saved_value(text)
                .as_object()
                .expect("an object")
                .keys()
                .cloned()
                .collect()
        };
        assert_eq!(keys(r#"{"mode":"yolo"}"#), ["mode"]);
        assert!(keys("{}").is_empty());
        assert_eq!(keys(r#"{"workflow":{"research":true}}"#), ["workflow"]);
    }

    /// The same inside a section: gsd-core lets a null there replace its default.
    #[test]
    fn a_section_serializes_only_the_keys_that_are_set() {
        for (section, key, value) in [
            ("git", "create_tag", json!(true)),
            ("workflow", "tdd_mode", json!(true)),
            ("workflow", "_auto_chain_active", json!(true)),
            ("hooks", "community", json!(true)),
            ("intel", "enabled", json!(true)),
            ("graphify", "auto_update", json!(true)),
            ("claude_orchestration", "enabled", json!(true)),
            ("statusline", "show_last_command", json!(true)),
            ("dynamic_routing", "enabled", json!(true)),
            ("review", "parallel_lanes", json!(true)),
            ("external_job", "artifact_dir", json!("jobs")),
            ("capabilities", "strict_known_registries", json!([])),
            ("features", "thinking_partner", json!(true)),
            ("gates", "execute_next_plan", json!(true)),
            ("planning", "pr_strict", json!(true)),
            ("plan_review", "source_grounding", json!(true)),
            ("planner", "stall_threshold_minutes", json!(5)),
            ("refactor", "trigger_enabled", json!(true)),
            ("security", "injection_blocking", json!(true)),
            ("autopause", "enabled", json!(true)),
            ("audit", "enabled", json!(true)),
            ("parallelization", "plan_level", json!(true)),
        ] {
            let input = json!({section: {key: value}});
            assert_eq!(saved_value(&input.to_string()), input, "{section}.{key}");
        }
        // One key with nothing else set, in the sections whose row above is one of several
        // fields that used to be written as null.
        for section in ["intel", "graphify", "external_job", "capabilities"] {
            let input = json!({section: {"a_key_of_a_later_release": 1}});
            assert_eq!(saved_value(&input.to_string()), input, "{section}");
        }
    }

    /// A deliberate barrier is not ours to drop on a save of an unrelated row.
    #[test]
    fn an_explicit_null_barrier_section_survives_a_save() {
        for section in NULL_BARRIER_SECTIONS {
            let saved = saved_value(&format!(r#"{{"{section}":null,"mode":"yolo"}}"#));
            assert_eq!(
                saved.pointer(&format!("/{section}")),
                Some(&serde_json::Value::Null),
                "{section}: {saved}"
            );
            assert_eq!(
                saved.pointer("/mode"),
                Some(&serde_json::Value::String("yolo".into()))
            );
        }
        let saved = saved_value(r#"{"hooks":null,"commit_docs":null,"granularity":""}"#);
        let obj = saved.as_object().unwrap();
        for gone in ["hooks", "commit_docs", "granularity"] {
            assert!(!obj.contains_key(gone), "{gone} was written: {saved}");
        }
    }

    /// Setting a key inside a null barrier section replaces the barrier.
    #[test]
    fn setting_a_key_under_a_null_barrier_writes_the_section() {
        let mut config = parse_gsd_config(r#"{"workflow":null}"#).unwrap();
        config
            .workflow
            .get_or_insert_with(WorkflowConfig::default)
            .research = Some(true);
        let saved: serde_json::Value =
            serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(
            saved.pointer("/workflow/research"),
            Some(&serde_json::Value::Bool(true))
        );
        assert!(saved["workflow"].is_object(), "{saved}");
    }

    /// The predicate is a port of upstream's `honorsGlobalDefaults` at v1.23.0.
    #[test]
    fn gsd_core_honors_global_default_matches_the_v1_23_0_loader() {
        for yes in [
            "model_profile",
            "granularity",
            "commit_docs",
            "planning.commit_docs",
            "workflow.research",
            "workflow.plan_check",
            "workflow.research_before_questions",
            "parallelization",
            "parallelization.enabled",
            "effort.agent_overrides",
            "dynamic_routing.enabled",
            "agent_skills",
        ] {
            assert!(gsd_core_honors_global_default(yes), "{yes}");
        }
        for no in [
            "runtime",
            "mode",
            "git.base_branch",
            "branching_strategy",
            "planning.search_gitignored",
            "search_gitignored",
            "workflow.mvp_mode",
            "workflow.auto_advance",
            "review.max_prompt_tokens",
            "hooks.context_warnings",
        ] {
            assert!(!gsd_core_honors_global_default(no), "{no}");
        }
    }

    /// `global_members_beneath` ports what `_deepMergeConfig` keeps of the
    /// global value beneath the project's (quick task 261201-aoy).
    #[test]
    fn global_members_beneath_follows_deep_merge_config() {
        use serde_json::json;
        let b = |g: serde_json::Value, p: serde_json::Value| global_members_beneath(&g, &p);
        assert_eq!(
            b(json!({"a":1,"b":2}), json!({"a":9})),
            Some(json!({"b":2}))
        );
        assert_eq!(
            b(
                json!({"agent_overrides":{"x":"high","y":"low"},"routing_tier_defaults":{"light":"low"}}),
                json!({"agent_overrides":{"x":"max"}})
            ),
            Some(json!({"agent_overrides":{"y":"low"},"routing_tier_defaults":{"light":"low"}}))
        );
        // A project null member wins.
        assert_eq!(
            b(json!({"a":1,"b":2}), json!({"a":null})),
            Some(json!({"b":2}))
        );
        // Arrays replace, never concatenate.
        assert_eq!(
            b(
                json!({"gsd-planner":["g"],"gsd-executor":["e"]}),
                json!({"gsd-planner":["l"]})
            ),
            Some(json!({"gsd-executor":["e"]}))
        );
        // A project scalar replaces a global object member.
        assert_eq!(b(json!({"a":{"x":1}}), json!({"a":"s"})), None);
        // A project object over a global scalar member also wins.
        assert_eq!(b(json!({"a":1}), json!({"a":{"x":1}})), None);
        // A global null member is left out.
        assert_eq!(b(json!({"a":null,"b":1}), json!({})), Some(json!({"b":1})));
        assert_eq!(b(json!({"a":null}), json!({})), None);
        // Non-object on either side.
        assert_eq!(b(json!({"a":1}), json!(null)), None);
        assert_eq!(b(json!({"a":1}), json!("opus")), None);
        // Nothing survives.
        assert_eq!(b(json!({"a":1}), json!({"a":2})), None);
    }

    /// A global array beneath a project object reads as its index members,
    /// each case taken from gsd-core v1.24.0's installed `loadConfig` on
    /// scratch configs (quick task 261201-nhf, I-nhf-1).
    #[test]
    fn global_members_beneath_spreads_a_global_array_like_deep_merge_config() {
        use serde_json::json;
        let b = |g: serde_json::Value, p: serde_json::Value| global_members_beneath(&g, &p);
        // loadConfig: fast_mode {"0":"a","1":"b","x":1}
        assert_eq!(
            b(json!(["a", "b"]), json!({"x":1})),
            Some(json!({"0":"a","1":"b"}))
        );
        // loadConfig: fast_mode {"0":"z","1":"b"} (the project's index key wins)
        assert_eq!(
            b(json!(["a", "b"]), json!({"0":"z"})),
            Some(json!({"1":"b"}))
        );
        // loadConfig: fast_mode {"x":1} (an empty array keeps nothing)
        assert_eq!(b(json!([]), json!({"x":1})), None);
        // loadConfig: {"0":null,"1":"b","x":1}; the null element is left out (I-aoy-2)
        assert_eq!(
            b(json!([null, "b"]), json!({"x":1})),
            Some(json!({"1":"b"}))
        );
        // loadConfig: fast_mode {"x":1} (typeof base !== 'object': never spread)
        assert_eq!(b(json!("ab"), json!({"x":1})), None);
        assert_eq!(b(json!(5), json!({"x":1})), None);
        // loadConfig: effort {"agent_overrides":{"0":"lo","1":"hi","gsd-planner":"max"}}
        assert_eq!(
            b(
                json!({"agent_overrides":["lo","hi"]}),
                json!({"agent_overrides":{"gsd-planner":"max"}})
            ),
            Some(json!({"agent_overrides":{"0":"lo","1":"hi"}}))
        );
        // loadConfig: models {"0":{"a":1,"b":2},"1":"s"}
        assert_eq!(
            b(json!([{"a":1},"s"]), json!({"0":{"b":2}})),
            Some(json!({"0":{"a":1},"1":"s"}))
        );
        // loadConfig: model_overrides {"gsd-planner":{"0":"g1","1":"g2","k":"v"}}
        assert_eq!(
            b(
                json!({"gsd-planner":["g1","g2"]}),
                json!({"gsd-planner":{"k":"v"}})
            ),
            Some(json!({"gsd-planner":{"0":"g1","1":"g2"}}))
        );
        // loadConfig: fast_mode ["z"] (a project array replaces)
        assert_eq!(b(json!(["a"]), json!(["z"])), None);
        assert_eq!(b(json!(["a"]), json!({"0":["z"]})), None);
    }

    /// `explicit_nulls` records the project's nulls for the display only
    /// (quick task 261201-aoy, I-aoy-4, T-aoy-03).
    #[test]
    fn parse_gsd_config_records_explicit_nulls_for_the_display() {
        let config = parse_gsd_config(
            r#"{"agent_skills":null,"commit_docs":null,"research":null,"planning":null,
                "dynamic_routing":{"enabled":null,"max_escalations":3},
                "workflow":{"research":null},
                "model_overrides":{"a":{"b":null}}}"#,
        )
        .unwrap();
        let mut nulls = config.explicit_nulls.clone();
        nulls.sort();
        assert_eq!(
            nulls,
            [
                "agent_skills",
                "commit_docs",
                "dynamic_routing.enabled",
                "planning",
                "research",
                "workflow.research"
            ]
        );
        assert_eq!(config.null_barrier_sections, ["planning"]);
        let mut cleared = config.clone();
        cleared.explicit_nulls.clear();
        assert_eq!(
            serialize_gsd_config(&config).unwrap(),
            serialize_gsd_config(&cleared).unwrap()
        );
        assert!(parse_gsd_config("{}").unwrap().explicit_nulls.is_empty());
    }

    /// The families `_globalDefaultsLayer` copies whole (quick task 261201-89j).
    #[test]
    fn gsd_core_merges_global_family_matches_the_v1_24_0_loader() {
        for yes in [
            "effort",
            "model_overrides",
            "models",
            "model_profile_overrides",
            "model_policy",
            "granularities",
            "fast_mode",
            "resolve_model_ids",
            "dynamic_routing.tier_models",
            "model_policy.provider",
        ] {
            assert!(gsd_core_merges_global_family(yes), "{yes}");
        }
        for no in [
            "research",
            "plan_checker",
            "verifier",
            "subagent_timeout",
            "research_before_questions",
            "commit_docs",
            "parallelization",
            "runtime",
            "agent_tools",
            "execute",
            "mempalace",
            "git.base_branch",
            "planning.sub_repos",
            "planning.commit_docs",
            "workflow.foo",
            "review.models",
        ] {
            assert!(!gsd_core_merges_global_family(no), "{no}");
        }
    }

    /// A key this build does not model must survive the parse, or a value saved as
    /// a whole would lose it.
    ///
    /// The assertion is byte equality of two successive serialisations rather
    /// than a key spot-check, because a spot-check passes on a writer that
    /// keeps the key and mangles its value.
    #[test]
    fn unknown_keys_survive_serialize_and_reparse() {
        let content = r#"{
            "workflow": { "research": true, "unknown_gsd_key": 7 },
            "brand_new_block": { "a": 1 },
            "review": { "models": { "codex": "gpt-5" } },
            "effort": { "planner": "high" }
        }"#;
        let config = parse_gsd_config(content).expect("a config with unknown keys still parses");

        assert_eq!(
            config.extra.get("brand_new_block"),
            Some(&serde_json::json!({ "a": 1 })),
            "an unmodelled TOP-LEVEL block was dropped on the way in"
        );
        assert_eq!(
            config.extra.get("effort"),
            Some(&serde_json::json!({ "planner": "high" }))
        );
        let wf = config.workflow.as_ref().expect("the workflow block parsed");
        assert_eq!(
            wf.research,
            Some(true),
            "a MODELLED sibling key still parses"
        );
        assert_eq!(
            wf.extra.get("unknown_gsd_key"),
            Some(&serde_json::json!(7)),
            "an unmodelled key NESTED in a modelled block was dropped"
        );
        assert!(
            !wf.extra.contains_key("research"),
            "flatten must remove the consumed keys, or the writer emits a duplicate"
        );
        let review = config.review.as_ref().expect("the review block parsed");
        assert_eq!(
            review.extra.get("models"),
            Some(&serde_json::json!({ "codex": "gpt-5" })),
            "gsd-core's templated review.models.<cli> family was dropped"
        );

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        let reserialized = serialize_gsd_config(&reparsed).expect("re-serialises");
        assert_eq!(
            serialized, reserialized,
            "the write path is not a fixed point: an unmodelled key changed \
             shape or vanished across one save/reload cycle"
        );
        assert!(serialized.contains("unknown_gsd_key"));
        assert!(serialized.contains("brand_new_block"));
        assert!(serialized.contains("\"codex\""));
    }

    /// The tracer key of quick task 260916-vqw: the one gsd-core 1.14 key the
    /// todo named by hand, modelled end to end.
    #[test]
    fn compact_content_is_a_modelled_workflow_key() {
        let config = parse_gsd_config(r#"{"workflow": {"compact_content": true}}"#).unwrap();
        let wf = config.workflow.as_ref().unwrap();
        assert_eq!(wf.compact_content, Some(true));
        assert!(
            !wf.extra.contains_key("compact_content"),
            "compact_content reached the pass-through map, so it is NOT modelled"
        );
        let reparsed = parse_gsd_config(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(
            reparsed.workflow.as_ref().unwrap().compact_content,
            Some(true)
        );
    }

    /// The tracer key of the gsd-core release-1.15.0 re-sync (quick task
    /// 260926-gtk), widened at the v1.20.0 sync (quick task 261103-f5i):
    /// `planner` is a typed block carrying all three documented keys. The two
    /// stall-tuning knobs used to stay in the pass-through map (260926-gtk
    /// I-3); gsd-core 1.20.0 (#3923) exposes them in `/gsd-config --advanced`,
    /// so they are typed now and nothing is left in `extra` for this fixture.
    #[test]
    fn planner_stall_keys_are_modelled_planner_keys() {
        let content = r#"{"planner":{"stall_detection_enabled":false,"stall_detect_interval_minutes":5,"stall_threshold_minutes":10}}"#;
        let config = parse_gsd_config(content).expect("the planner fixture parses");
        let planner = config.planner.as_ref().expect("planner is a typed block");
        assert_eq!(planner.stall_detection_enabled, Some(false));
        assert_eq!(planner.stall_detect_interval_minutes, Some(5));
        assert_eq!(planner.stall_threshold_minutes, Some(10));
        assert!(
            planner.extra.is_empty(),
            "all three documented planner keys are typed, so the pass-through map is empty, got {:?}",
            planner.extra.keys().collect::<Vec<_>>()
        );
        assert!(
            !config.extra.contains_key("planner"),
            "planner fell through to the top-level pass-through map, so it is NOT modelled"
        );

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over the planner block"
        );
        let re_planner = reparsed.planner.as_ref().unwrap();
        assert_eq!(re_planner.stall_detection_enabled, Some(false));
        assert_eq!(re_planner.stall_detect_interval_minutes, Some(5));
        assert_eq!(re_planner.stall_threshold_minutes, Some(10));

        // An unset minute value serialises as an absent key, never a null.
        let only_bool =
            parse_gsd_config(r#"{"planner":{"stall_detection_enabled":true}}"#).unwrap();
        let out: serde_json::Value =
            serde_json::from_str(&serialize_gsd_config(&only_bool).unwrap()).unwrap();
        let planner_obj = out.get("planner").and_then(|p| p.as_object()).unwrap();
        assert!(!planner_obj.contains_key("stall_threshold_minutes"));
        assert!(!planner_obj.contains_key("stall_detect_interval_minutes"));
    }

    /// The second gsd-core release-1.15.0 key (#4223, capability-registered in
    /// capabilities/ui/capability.json rather than the schema manifest).
    #[test]
    fn ui_interaction_capture_is_a_modelled_workflow_key() {
        let config = parse_gsd_config(r#"{"workflow": {"ui_interaction_capture": true}}"#).unwrap();
        let wf = config.workflow.as_ref().unwrap();
        assert_eq!(wf.ui_interaction_capture, Some(true));
        assert!(
            !wf.extra.contains_key("ui_interaction_capture"),
            "ui_interaction_capture reached the pass-through map, so it is NOT modelled"
        );
        let reparsed = parse_gsd_config(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(
            reparsed.workflow.as_ref().unwrap().ui_interaction_capture,
            Some(true)
        );

        let without = parse_gsd_config(r#"{"workflow": {"research": true}}"#).unwrap();
        assert!(
            !serialize_gsd_config(&without)
                .unwrap()
                .contains("ui_interaction_capture"),
            "an unset ui_interaction_capture was invented on save"
        );
    }

    /// The two keys gsd-core v1.16.0 added (quick task 261012-jqb):
    /// `gates.confirm_milestone_scope` (ded8b6259, #4974) and `audit.enabled`
    /// (af464656e, #4975). Both are typed, neither leaks into a pass-through
    /// map, and the save path is a fixed point over them.
    #[test]
    fn the_gsd_core_1_16_0_keys_are_modelled() {
        let content =
            r#"{"gates":{"confirm_milestone_scope":false},"audit":{"enabled":true,"zz_probe":1}}"#;
        let config = parse_gsd_config(content).expect("the v1.16.0 fixture parses");
        assert_eq!(
            config.gates.as_ref().unwrap().confirm_milestone_scope,
            Some(false)
        );
        let audit = config.audit.as_ref().expect("audit is a typed block");
        assert_eq!(audit.enabled, Some(true));
        let extra: Vec<&str> = audit.extra.keys().map(String::as_str).collect();
        assert_eq!(
            extra,
            ["zz_probe"],
            "the audit pass-through map must hold exactly the probe"
        );
        assert!(
            !config.extra.contains_key("audit") && !config.extra.contains_key("gates"),
            "a v1.16.0 block fell through to the top-level pass-through map"
        );

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over the v1.16.0 keys"
        );
        assert_eq!(
            reparsed.gates.as_ref().unwrap().confirm_milestone_scope,
            Some(false)
        );
        assert_eq!(reparsed.audit.as_ref().unwrap().enabled, Some(true));

        assert!(
            !serialize_gsd_config(&GsdConfig::default())
                .unwrap()
                .contains("audit"),
            "a default config invented an audit block"
        );
        assert!(parse_gsd_config("{}").unwrap().audit.is_none());

        // INFERRED I-2 (accepted divergence, pinned): gsd-core reads a string
        // "true" as off; this build refuses to parse the file at all, and a
        // failed parse draws no rows and so cannot save over it.
        assert!(
            parse_gsd_config(r#"{"audit":{"enabled":"true"}}"#).is_none(),
            "a non-boolean audit.enabled became lenient — make that deliberate"
        );
    }

    /// The six `gates.*` keys gsd-core v1.16.0 removed (ded8b6259, #4974) and
    /// the two `safety.*` keys removed with them are no longer typed, but a
    /// pre-1.16.0 file that carries them must keep every one, with its exact
    /// value, through a save (T-jqb-01).
    ///
    /// Compared through `serde_json::to_value(..).pointer(..)` rather than
    /// struct fields: the struct no longer HAS those fields, and the property
    /// that matters is what the written file contains.
    #[test]
    fn the_gates_keys_gsd_core_1_16_0_removed_round_trip_through_extra() {
        let content = r#"{
            "gates": {
                "confirm_breakdown": false,
                "confirm_phases": true,
                "confirm_plan": false,
                "confirm_project": true,
                "confirm_roadmap": false,
                "confirm_transition": false,
                "confirm_milestone_scope": true,
                "execute_next_plan": true,
                "issues_review": true
            },
            "safety": {
                "always_confirm_destructive": true,
                "always_confirm_external_services": false
            }
        }"#;
        let original: serde_json::Value = serde_json::from_str(content).unwrap();
        let config = parse_gsd_config(content).expect("a pre-1.16.0 config still parses");

        let gates = config.gates.as_ref().unwrap();
        assert_eq!(gates.execute_next_plan, Some(true));
        assert_eq!(gates.confirm_transition, Some(false));
        assert_eq!(gates.confirm_milestone_scope, Some(true));
        const REMOVED: [&str; 6] = [
            "confirm_breakdown",
            "confirm_phases",
            "confirm_plan",
            "confirm_project",
            "confirm_roadmap",
            "issues_review",
        ];
        let mut extra: Vec<&str> = gates.extra.keys().map(String::as_str).collect();
        extra.sort_unstable();
        assert_eq!(
            extra, REMOVED,
            "exactly the six removed keys belong in gates.extra"
        );
        for key in REMOVED {
            assert_eq!(
                gates.extra.get(key),
                original.pointer(&format!("/gates/{key}")),
                "gates.{key} lost its value on parse"
            );
        }
        assert!(
            config.extra.contains_key("safety"),
            "safety is unmodelled and must sit in the top-level extra map"
        );

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        let written = serde_json::to_value(&reparsed).unwrap();
        for pointer in REMOVED.iter().map(|key| format!("/gates/{key}")).chain(
            [
                "always_confirm_destructive",
                "always_confirm_external_services",
            ]
            .iter()
            .map(|key| format!("/safety/{key}")),
        ) {
            assert_eq!(
                written.pointer(&pointer),
                original.pointer(&pointer),
                "{pointer} did not survive a save"
            );
            assert!(written.pointer(&pointer).is_some(), "{pointer} vanished");
        }
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over a pre-1.16.0 gates block"
        );
    }

    /// Every `workflow.*` key the gsd-core 1.14.0 re-sync added, parsed from
    /// GSD's own spelling and round-tripped.
    ///
    /// The round trip is the load-bearing half: a field that parses and then
    /// serialises under a different name, or not at all, is a key the Defaults
    /// tab can read and cannot save — which is the failure mode the whole quick
    /// task exists to remove.
    #[test]
    fn the_resynced_workflow_keys_parse_and_round_trip() {
        let content = r#"{
            "workflow": {
                "agent_hint_routing": false,
                "cross_runtime_execution": true,
                "auto_prune_state": true,
                "build_command": "cargo build",
                "code_review_depth_overrides": [{ "paths": ["src/auth"], "depth": "deep" }],
                "code_review_point": "execute:wave:post",
                "compact_content": true,
                "context_coverage_gate": false,
                "context_drift_action": "block",
                "context_drift_precheck": false,
                "deep_verify": true,
                "deep_verify_all_phases": false,
                "advisor_prefilter": true,
                "cross_ai_command": "codex exec -",
                "cross_ai_execution": true,
                "cross_ai_timeout": 600,
                "drift_action": "auto-remap",
                "drift_threshold": 5,
                "human_verify_mode": "mid-flight",
                "inline_plan_threshold": 4,
                "live_dom_uat": true,
                "max_discuss_passes": 2,
                "plan_bounce": true,
                "plan_bounce_passes": 3,
                "plan_bounce_script": "./scripts/bounce.sh",
                "plan_review_convergence": true,
                "post_planning_gaps": false,
                "security_enforcement": false,
                "smart_zone_tokens": 125000,
                "test_command": "cargo test --no-fail-fast",
                "worktree_skip_hooks": true
            }
        }"#;
        let config = parse_gsd_config(content).expect("the re-synced workflow fixture parses");
        let wf = config.workflow.as_ref().expect("the workflow block parsed");

        assert!(
            wf.extra.is_empty(),
            "these keys are supposed to be MODELLED, but {:?} fell through to the \
             pass-through map",
            wf.extra.keys().collect::<Vec<_>>()
        );

        assert_eq!(wf.agent_hint_routing, Some(false));
        assert_eq!(wf.cross_runtime_execution, Some(true));
        assert_eq!(wf.auto_prune_state, Some(true));
        assert_eq!(wf.build_command.as_deref(), Some("cargo build"));
        assert!(wf.code_review_depth_overrides.as_ref().unwrap().is_array());
        assert_eq!(wf.code_review_point.as_deref(), Some("execute:wave:post"));
        assert_eq!(wf.compact_content, Some(true));
        assert_eq!(wf.context_coverage_gate, Some(false));
        assert_eq!(wf.context_drift_action.as_deref(), Some("block"));
        assert_eq!(wf.context_drift_precheck, Some(false));
        assert_eq!(wf.deep_verify, Some(true));
        assert_eq!(wf.deep_verify_all_phases, Some(false));
        assert_eq!(wf.advisor_prefilter, Some(true));
        assert_eq!(wf.cross_ai_command.as_deref(), Some("codex exec -"));
        assert_eq!(wf.cross_ai_execution, Some(true));
        assert_eq!(wf.cross_ai_timeout, Some(600));
        assert_eq!(wf.drift_action.as_deref(), Some("auto-remap"));
        assert_eq!(wf.drift_threshold, Some(5));
        assert_eq!(wf.human_verify_mode.as_deref(), Some("mid-flight"));
        assert_eq!(wf.inline_plan_threshold, Some(4));
        assert_eq!(wf.live_dom_uat, Some(true));
        assert_eq!(wf.max_discuss_passes, Some(2));
        assert_eq!(wf.plan_bounce, Some(true));
        assert_eq!(wf.plan_bounce_passes, Some(3));
        assert_eq!(
            wf.plan_bounce_script.as_deref(),
            Some("./scripts/bounce.sh")
        );
        assert_eq!(wf.plan_review_convergence, Some(true));
        assert_eq!(wf.post_planning_gaps, Some(false));
        assert_eq!(wf.security_enforcement, Some(false));
        assert_eq!(wf.smart_zone_tokens, Some(125000));
        assert_eq!(
            wf.test_command.as_deref(),
            Some("cargo test --no-fail-fast")
        );
        assert_eq!(wf.worktree_skip_hooks, Some(true));

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        let rwf = reparsed.workflow.as_ref().unwrap();
        assert_eq!(rwf.agent_hint_routing, Some(false));
        assert_eq!(rwf.cross_runtime_execution, Some(true));
        assert_eq!(rwf.deep_verify, Some(true));
        assert_eq!(rwf.deep_verify_all_phases, Some(false));
        assert_eq!(rwf.advisor_prefilter, Some(true));
        assert_eq!(rwf.smart_zone_tokens, Some(125000));
        assert_eq!(rwf.human_verify_mode.as_deref(), Some("mid-flight"));
        assert_eq!(
            rwf.test_command.as_deref(),
            Some("cargo test --no-fail-fast")
        );
        assert!(rwf.code_review_depth_overrides.as_ref().unwrap().is_array());
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over the re-synced keys"
        );
    }

    /// A `workflow` block that names none of the new keys leaves every one of
    /// them unset, so an untouched project's config is not rewritten with
    /// defaults this build invented.
    #[test]
    fn the_resynced_workflow_keys_default_to_unset() {
        let config = parse_gsd_config(r#"{"workflow": {"research": true}}"#).unwrap();
        let wf = config.workflow.as_ref().unwrap();
        assert!(wf.agent_hint_routing.is_none());
        assert!(wf.cross_runtime_execution.is_none());
        assert!(wf.deep_verify.is_none());
        assert!(wf.deep_verify_all_phases.is_none());
        assert!(wf.advisor_prefilter.is_none());
        assert!(wf.build_command.is_none());
        assert!(wf.code_review_point.is_none());
        assert!(wf.compact_content.is_none());
        assert!(wf.smart_zone_tokens.is_none());
        assert!(wf.worktree_skip_hooks.is_none());
        let serialized = serialize_gsd_config(&config).unwrap();
        assert!(!serialized.contains("agent_hint_routing"));
        assert!(!serialized.contains("cross_runtime_execution"));
        assert!(!serialized.contains("deep_verify"));
        assert!(!serialized.contains("advisor_prefilter"));
        assert!(!serialized.contains("smart_zone_tokens"));
    }

    /// The 30 non-`workflow` keys the gsd-core 1.14.0 re-sync added, including
    /// four blocks this build had never seen at all — less the six `gates.*`
    /// keys since retired at v1.16.0 (quick task 261012-jqb), which are covered
    /// by `the_gates_keys_gsd_core_1_16_0_removed_round_trip_through_extra`.
    #[test]
    fn the_resynced_non_workflow_keys_parse_and_round_trip() {
        let content = r#"{
            "context_window": 1000000,
            "features": { "global_learnings": true, "thinking_partner": true },
            "gates": {
                "confirm_transition": false,
                "execute_next_plan": false
            },
            "planning": {
                "chunked_parallel": true,
                "commit_docs": false,
                "pr_strict": true,
                "search_gitignored": true,
                "sub_repos": ["backend", "frontend"]
            },
            "plan_review": {
                "source_grounding": false,
                "source_grounding_authority": "intel"
            },
            "git": {
                "create_tag": false,
                "allow_default_branch_commits": true,
                "protected_branches": ["release", "staging"]
            },
            "hooks": {
                "workflow_guard": true,
                "context_warning_threshold": 40,
                "context_critical_threshold": 20,
                "secret_read_exempt": [".env.production"]
            },
            "graphify": { "auto_update": true },
            "statusline": {
                "context_position": "front",
                "show_last_command": true,
                "show_state_freshness": true
            },
            "dynamic_routing": { "enabled": true, "escalate_on_failure": false }
        }"#;
        let config = parse_gsd_config(content).expect("the re-synced fixture parses");

        assert_eq!(config.context_window, Some(1_000_000));
        let features = config.features.as_ref().unwrap();
        assert_eq!(features.global_learnings, Some(true));
        assert_eq!(features.thinking_partner, Some(true));
        let gates = config.gates.as_ref().unwrap();
        assert_eq!(gates.confirm_transition, Some(false));
        assert_eq!(gates.execute_next_plan, Some(false));
        assert!(
            gates.extra.is_empty(),
            "a gates.* key fell through: {:?}",
            gates.extra
        );
        let planning = config.planning.as_ref().unwrap();
        assert_eq!(planning.chunked_parallel, Some(true));
        assert_eq!(planning.commit_docs, Some(false));
        assert_eq!(planning.pr_strict, Some(true));
        assert_eq!(planning.search_gitignored, Some(true));
        assert!(planning.sub_repos.as_ref().unwrap().is_array());
        // The namespaced spellings are a DIFFERENT path from the top-level
        // ones, and modelling both is deliberate — see `GsdConfig::planning`.
        assert!(
            config.commit_docs.is_none() && config.search_gitignored.is_none(),
            "planning.* leaked into the top-level keys, so the tab would show a \
             value at a path the file does not use"
        );
        let review = config.plan_review.as_ref().unwrap();
        assert_eq!(review.source_grounding, Some(false));
        assert_eq!(review.source_grounding_authority.as_deref(), Some("intel"));
        let git = config.git.as_ref().unwrap();
        assert_eq!(git.create_tag, Some(false));
        assert_eq!(git.allow_default_branch_commits, Some(true));
        assert!(git.protected_branches.as_ref().unwrap().is_array());
        let hooks = config.hooks.as_ref().unwrap();
        assert_eq!(hooks.workflow_guard, Some(true));
        assert!(hooks.secret_read_exempt.as_ref().unwrap().is_array());
        assert_eq!(hooks.context_warning_threshold, Some(40));
        assert_eq!(hooks.context_critical_threshold, Some(20));
        assert_eq!(config.graphify.as_ref().unwrap().auto_update, Some(true));
        let sl = config.statusline.as_ref().unwrap();
        assert_eq!(sl.context_position.as_deref(), Some("front"));
        assert_eq!(sl.show_last_command, Some(true));
        assert_eq!(sl.show_state_freshness, Some(true));
        let dr = config.dynamic_routing.as_ref().unwrap();
        assert_eq!(dr.enabled, Some(true));
        assert_eq!(dr.escalate_on_failure, Some(false));

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        assert_eq!(reparsed.context_window, Some(1_000_000));
        assert_eq!(
            reparsed.gates.as_ref().unwrap().confirm_transition,
            Some(false)
        );
        assert_eq!(
            reparsed
                .plan_review
                .as_ref()
                .unwrap()
                .source_grounding_authority
                .as_deref(),
            Some("intel")
        );
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over the re-synced blocks"
        );
    }

    /// The re-synced blocks are omitted entirely from a default config, so
    /// saving an untouched project does not invent `gates` / `features` /
    /// `planning` / `plan_review` / `planner` sections gsd-core never saw.
    #[test]
    fn the_resynced_blocks_are_absent_from_a_default_config() {
        let serialized = serialize_gsd_config(&GsdConfig::default()).unwrap();
        for block in [
            "features",
            "gates",
            "planning",
            "plan_review",
            "planner",
            "context_window",
            "audit",
        ] {
            assert!(
                !serialized.contains(block),
                "a default config emitted {block:?}"
            );
        }
        let empty = parse_gsd_config("{}").unwrap();
        assert!(empty.features.is_none());
        assert!(empty.gates.is_none());
        assert!(empty.planning.is_none());
        assert!(empty.plan_review.is_none());
        assert!(empty.planner.is_none());
        assert!(empty.context_window.is_none());
        assert!(empty.audit.is_none());
    }

    /// ID-1: the baseline a future sync diffs from has to be measured, and a
    /// placeholder left in it is worse than no constant at all.
    #[test]
    fn the_gsd_core_sync_baseline_is_recorded() {
        assert!(
            GSD_CORE_SYNCED_VERSION
                .split('.')
                .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())),
            "GSD_CORE_SYNCED_VERSION is {GSD_CORE_SYNCED_VERSION:?}, which is not a \
             package.json version — re-measure it, do not guess"
        );
        assert!(
            GSD_CORE_SYNCED_COMMIT.starts_with('v') && GSD_CORE_SYNCED_COMMIT.len() >= 7,
            "GSD_CORE_SYNCED_COMMIT is {GSD_CORE_SYNCED_COMMIT:?}, which is not a \
             `git describe --tags --always` output"
        );
        assert!(
            GSD_CORE_SYNCED_COMMIT.contains(GSD_CORE_SYNCED_VERSION),
            "the commit describe {GSD_CORE_SYNCED_COMMIT:?} does not name version \
             {GSD_CORE_SYNCED_VERSION:?} — the two halves of the baseline were \
             measured at different times"
        );

        // The installed-GSD comparison (quick 260926-j0a) uses these two as the
        // floor and ceiling of the in-sync range, and `relation_to_synced`
        // `.expect()`s that both parse.
        use crate::state_reader::gsd_install::GsdVersion;
        let floor = GsdVersion::parse(GSD_CORE_SYNCED_VERSION)
            .expect("GSD_CORE_SYNCED_VERSION must be a semver version");
        let ceiling = GsdVersion::parse(GSD_CORE_SYNCED_TREE_VERSION)
            .expect("GSD_CORE_SYNCED_TREE_VERSION must be a semver version");
        assert_ne!(
            floor.precedence_cmp(&ceiling),
            std::cmp::Ordering::Greater,
            "the oracle pin {GSD_CORE_SYNCED_VERSION:?} is above the synced tree \
             {GSD_CORE_SYNCED_TREE_VERSION:?} — the in-sync range is empty"
        );
    }

    /// Quick task 260926-jnf (T-jnf-05, T-jnf-04). gsd-core types the three
    /// search-provider slots `string | boolean | null` — a string is the API
    /// key itself. Typed `Option<bool>` here, a key made the WHOLE file a parse
    /// failure (no Defaults rows, and the serde error quoted it into the log).
    #[test]
    fn a_search_provider_slot_holding_an_api_key_parses_and_round_trips_secret() {
        let content = r#"{"brave_search":"BSA-SECRET-Q7Z9","firecrawl":true,"exa_search":null}"#;
        let config = parse_gsd_config(content).expect("an API-key string in a search slot parses");
        assert_eq!(
            config.brave_search,
            Some(ApiKeySetting::Key("BSA-SECRET-Q7Z9".to_string()))
        );
        assert_eq!(config.firecrawl, Some(ApiKeySetting::Flag(true)));
        assert_eq!(config.exa_search, None);

        let serialized = serialize_gsd_config(&config).expect("serialises");
        let reparsed = parse_gsd_config(&serialized).expect("re-parses");
        assert_eq!(
            serialized,
            serialize_gsd_config(&reparsed).unwrap(),
            "the save path is not a fixed point over the search-provider slots"
        );
        assert_eq!(reparsed.brave_search, config.brave_search);

        let debug = format!("{config:?}");
        assert!(
            !debug.contains("BSA-SECRET-Q7Z9") && !debug.contains("Q7Z9"),
            "Debug of a config printed the API key: {debug}"
        );
    }

    /// Quick task 260926-jnf: the seven real top-level gsd-core keys that were
    /// still pass-through are TYPED, so none of them lands in `extra`, and an
    /// untouched config does not invent them on save.
    #[test]
    fn the_promoted_top_level_keys_are_typed_not_extra() {
        let config = parse_gsd_config(
            r#"{"runtime":"codex","context_profile":"review","agent_skills":{},"tavily_search":"T-SECRET-M1M1","jina":true}"#,
        )
        .expect("the promoted-key fixture parses");
        assert_eq!(config.runtime.as_deref(), Some("codex"));
        assert_eq!(config.context_profile.as_deref(), Some("review"));
        assert_eq!(config.agent_skills, Some(serde_json::json!({})));
        assert_eq!(
            config.tavily_search,
            Some(ApiKeySetting::Key("T-SECRET-M1M1".to_string()))
        );
        assert_eq!(config.jina, Some(ApiKeySetting::Flag(true)));
        assert!(config.ref_search.is_none() && config.perplexity.is_none());
        assert!(
            config.extra.is_empty(),
            "a promoted key fell through to the pass-through map: {:?}",
            config.extra.keys().collect::<Vec<_>>()
        );

        let empty = serialize_gsd_config(&parse_gsd_config("{}").unwrap()).unwrap();
        for key in [
            "tavily_search",
            "ref_search",
            "perplexity",
            "jina",
            "runtime",
            "context_profile",
            "agent_skills",
        ] {
            assert!(
                !empty.contains(key),
                "an unset `{key}` was invented on save"
            );
        }
    }

    /// Quick task 261130-mh5 (gsd-core v1.24.0, #4942): `serply_search` is a
    /// search-provider slot that may hold an API key, typed like its
    /// neighbours, never pass-through, and never printed.
    #[test]
    fn serply_search_is_an_api_key_slot_not_extra() {
        let config = parse_gsd_config(r#"{"serply_search":"S-SECRET-N2N2"}"#)
            .expect("a key in the serply_search slot parses");
        assert_eq!(
            config.serply_search,
            Some(ApiKeySetting::Key("S-SECRET-N2N2".to_string()))
        );
        assert!(
            config.extra.is_empty(),
            "serply_search fell through to the pass-through map: {:?}",
            config.extra.keys().collect::<Vec<_>>()
        );
        assert!(
            !format!("{config:?}").contains("S-SECRET"),
            "the Debug output of a config carries a serply_search key"
        );

        let flag = parse_gsd_config(r#"{"serply_search":false}"#).unwrap();
        assert_eq!(flag.serply_search, Some(ApiKeySetting::Flag(false)));
        assert!(flag.extra.is_empty());

        let empty = serialize_gsd_config(&parse_gsd_config("{}").unwrap()).unwrap();
        assert!(
            !empty.contains("serply_search"),
            "an unset `serply_search` was invented on save"
        );
    }

    #[test]
    fn post_merge_gate_and_keenable_search_are_typed_not_extra() {
        let raw =
            r#"{"keenable_search":"K-SECRET-P3P3","workflow":{"post_merge_gate":"on_merge"}}"#;
        let config = parse_gsd_config(raw).expect("both keys parse");
        assert_eq!(
            config.keenable_search,
            Some(ApiKeySetting::Key("K-SECRET-P3P3".to_string()))
        );
        let workflow = config.workflow.as_ref().unwrap();
        assert_eq!(workflow.post_merge_gate.as_deref(), Some("on_merge"));
        assert!(config.extra.is_empty() && workflow.extra.is_empty());
        assert!(!format!("{config:?}").contains("K-SECRET"));

        let saved: serde_json::Value =
            serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap();
        let expected: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(saved["keenable_search"], expected["keenable_search"]);
        assert_eq!(saved["workflow"], expected["workflow"]);

        let empty = serialize_gsd_config(&parse_gsd_config(r#"{"workflow":{}}"#).unwrap()).unwrap();
        for key in ["keenable_search", "post_merge_gate"] {
            assert!(!empty.contains(key), "an unset `{key}` was invented");
        }
    }

    /// gsd-core v1.25.0 (quick task 261212-fpx): `git.commit_timeout_ms`,
    /// `webrouter_search` and the `autopause` block are typed fields, never
    /// pass-through, and unmodelled members survive.
    #[test]
    fn commit_timeout_webrouter_and_autopause_are_typed_not_extra() {
        let text = r#"{
            "webrouter_search": true,
            "git": {"create_tag": true, "commit_timeout_ms": 60000},
            "autopause": {
                "enabled": true,
                "threshold_used_pct": 70,
                "request_interval_minutes": 30,
                "pending_ttl_minutes": 45,
                "guard_command": "guard-cmd",
                "clear_command": "clear-cmd",
                "claim_command": "claim-cmd",
                "context_command": "context-cmd"
            }
        }"#;
        let config = parse_gsd_config(text).expect("the v1.25.0 keys parse");
        assert_eq!(config.webrouter_search, Some(true));
        let git = config.git.as_ref().expect("git block");
        assert_eq!(
            git.commit_timeout_ms.as_ref().and_then(|n| n.as_u64()),
            Some(60000)
        );
        assert!(git.extra.is_empty(), "git fell through: {:?}", git.extra);
        let ap = config.autopause.as_ref().expect("autopause block");
        assert_eq!(ap.enabled, Some(true));
        assert_eq!(ap.guard_command.as_deref(), Some("guard-cmd"));
        assert_eq!(ap.context_command.as_deref(), Some("context-cmd"));
        assert!(
            ap.extra.is_empty(),
            "autopause fell through: {:?}",
            ap.extra
        );
        assert!(
            config.extra.is_empty(),
            "a v1.25.0 key fell through to the top-level pass-through map: {:?}",
            config.extra.keys().collect::<Vec<_>>()
        );
        let again = parse_gsd_config(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(&config).unwrap(),
            serde_json::to_value(&again).unwrap(),
            "the v1.25.0 keys do not round-trip"
        );

        // I-fpx-1: hand-edited out-of-range or fractional values are kept.
        for raw in ["1.5", "0", "-1", "3600001"] {
            let c = parse_gsd_config(&format!(r#"{{"git":{{"commit_timeout_ms":{raw}}}}}"#))
                .unwrap_or_else(|| panic!("commit_timeout_ms {raw} did not parse"));
            assert!(c.git.unwrap().commit_timeout_ms.is_some());
        }
        let c = parse_gsd_config(r#"{"autopause":{"threshold_used_pct":500}}"#).unwrap();
        assert!(c.autopause.unwrap().threshold_used_pct.is_some());

        // The accepted I-5 divergence: a wrongly typed value fails the whole parse.
        assert!(parse_gsd_config(r#"{"git":{"commit_timeout_ms":"60000"}}"#).is_none());
        assert!(parse_gsd_config(r#"{"autopause":{"enabled":"yes"}}"#).is_none());

        // Unmodelled members and the flat spelling survive.
        let kept = parse_gsd_config(
            r#"{"autopause":{"enabled":true,"future_key":1},"autopause.enabled":false}"#,
        )
        .unwrap();
        assert!(kept
            .autopause
            .as_ref()
            .unwrap()
            .extra
            .contains_key("future_key"));
        assert!(kept.extra.contains_key("autopause.enabled"));
        let kept2 = parse_gsd_config(&serialize_gsd_config(&kept).unwrap()).unwrap();
        assert!(kept2
            .autopause
            .as_ref()
            .unwrap()
            .extra
            .contains_key("future_key"));
        assert!(kept2.extra.contains_key("autopause.enabled"));

        let empty = serialize_gsd_config(&parse_gsd_config("{}").unwrap()).unwrap();
        for key in ["autopause", "webrouter_search", "commit_timeout_ms"] {
            assert!(
                !empty.contains(key),
                "an unset `{key}` was invented on save"
            );
        }
    }

    /// T-jnf-03: serde's Display quotes the offending value, so logging it
    /// would put a mistyped secret into the log file. The summary carries
    /// only the error category and position.
    #[test]
    fn a_config_parse_error_summary_never_quotes_the_value_secret() {
        let e = serde_json::from_str::<GsdConfig>(r#"{"workflow":{"research":"sk-SECRET-F6Y4"}}"#)
            .expect_err("a string where a boolean belongs is a parse error");
        assert!(
            e.to_string().contains("F6Y4"),
            "precondition: the raw serde Display DOES quote the value: {e}"
        );
        let summary = parse_error_summary(&e);
        assert!(
            !summary.contains("F6Y4") && !summary.contains("SECRET"),
            "{summary}"
        );
        assert!(summary.contains(&format!("line {}", e.line())), "{summary}");
    }

    #[test]
    fn test_default_config_omits_new_toplevel_keys() {
        let config = GsdConfig::default();
        let serialized = serialize_gsd_config(&config).unwrap();
        assert!(!serialized.contains("claude_orchestration"));
        assert!(!serialized.contains("statusline"));
        assert!(!serialized.contains("dynamic_routing"));
        assert!(!serialized.contains("external_job"));
        assert!(!serialized.contains("capabilities"));
        assert!(!serialized.contains("phase_id_convention"));
        assert!(!serialized.contains("claude_md_path"));
        assert!(!serialized.contains("sub_repos"));
        assert!(!serialized.contains("refactor"));
        assert!(!serialized.contains("security"));
    }

    /// Quick task 261201-89l: the documented object form of `parallelization`
    /// used to fail the whole file (the field was a plain boolean).
    #[test]
    fn parallelization_object_form_parses_and_round_trips() {
        let input = serde_json::json!({
            "enabled": true, "plan_level": true, "task_level": false,
            "skip_checkpoints": true, "max_concurrent_agents": 3,
            "min_plans_for_parallel": 2
        });
        let text = serde_json::json!({ "mode": "yolo", "parallelization": input }).to_string();
        let config = parse_gsd_config(&text).expect("the object form parses");
        let Some(ParallelizationSetting::Block(block)) = config.parallelization.as_ref() else {
            panic!("expected the object form: {:?}", config.parallelization);
        };
        assert_eq!(block.enabled, Some(true));
        assert_eq!(block.plan_level, Some(true));
        assert_eq!(block.task_level, Some(false));
        assert_eq!(block.skip_checkpoints, Some(true));
        assert_eq!(block.max_concurrent_agents, Some(3));
        assert_eq!(block.min_plans_for_parallel, Some(2));
        assert!(block.extra.is_empty(), "{:?}", block.extra);
        let back: serde_json::Value =
            serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(back.pointer("/parallelization"), Some(&input));
        assert_eq!(back.pointer("/mode"), Some(&serde_json::json!("yolo")));

        let flag = parse_gsd_config(r#"{"parallelization": false}"#).unwrap();
        assert_eq!(
            flag.parallelization,
            Some(ParallelizationSetting::Flag(false))
        );
        let empty = parse_gsd_config(r#"{"parallelization": {}}"#).unwrap();
        assert_eq!(
            empty.parallelization,
            Some(ParallelizationSetting::Block(
                ParallelizationConfig::default()
            ))
        );
        let absent = parse_gsd_config(r#"{"mode":"yolo"}"#).unwrap();
        assert!(absent.parallelization.is_none());
        assert!(!serialize_gsd_config(&absent)
            .unwrap()
            .contains("parallelization"));

        let extra = parse_gsd_config(r#"{"parallelization": {"zz_member": 1}}"#).unwrap();
        let back: serde_json::Value =
            serde_json::from_str(&serialize_gsd_config(&extra).unwrap()).unwrap();
        assert_eq!(
            back.pointer("/parallelization"),
            Some(&serde_json::json!({"zz_member": 1}))
        );
    }

    #[test]
    fn parallelization_malformed_values_parse_and_round_trip_verbatim() {
        for bad in [
            serde_json::json!(5),
            serde_json::json!("yes"),
            serde_json::json!([1]),
            serde_json::json!({"enabled": "yes", "max_concurrent_agents": 7}),
            serde_json::json!({"max_concurrent_agents": -1}),
        ] {
            let text = serde_json::json!({ "mode": "yolo", "parallelization": bad }).to_string();
            let config = parse_gsd_config(&text).expect("a malformed value never fails the file");
            assert_eq!(config.mode, "yolo");
            assert_eq!(
                config.parallelization,
                Some(ParallelizationSetting::Malformed(bad.clone()))
            );
            let back: serde_json::Value =
                serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap();
            assert_eq!(back.pointer("/parallelization"), Some(&bad));
        }
    }

    #[test]
    fn parallelization_shorthand_setter_keeps_the_files_shape() {
        let mut c = GsdConfig::default();
        assert_eq!(c.parallelization_enabled(), None);
        assert!(c.set_parallelization_enabled(Some(false)));
        assert_eq!(c.parallelization, Some(ParallelizationSetting::Flag(false)));

        c.parallelization = Some(ParallelizationSetting::Flag(true));
        assert!(c.set_parallelization_enabled(Some(false)));
        assert_eq!(c.parallelization, Some(ParallelizationSetting::Flag(false)));
        assert_eq!(c.parallelization_enabled(), Some(false));
        assert!(c.set_parallelization_enabled(None));
        assert_eq!(c.parallelization, None);

        c.parallelization = Some(ParallelizationSetting::Block(ParallelizationConfig {
            enabled: Some(true),
            max_concurrent_agents: Some(3),
            ..ParallelizationConfig::default()
        }));
        assert!(c.set_parallelization_enabled(Some(false)));
        let Some(ParallelizationSetting::Block(b)) = c.parallelization.as_ref() else {
            panic!("a block stays a block");
        };
        assert_eq!((b.enabled, b.max_concurrent_agents), (Some(false), Some(3)));
        assert!(c.set_parallelization_enabled(None));
        let Some(ParallelizationSetting::Block(b)) = c.parallelization.as_ref() else {
            panic!("clearing a block's enabled keeps the block");
        };
        assert_eq!((b.enabled, b.max_concurrent_agents), (None, Some(3)));
        assert_eq!(c.parallelization_enabled(), None);

        let bad = ParallelizationSetting::Malformed(serde_json::json!(5));
        c.parallelization = Some(bad.clone());
        assert!(!c.set_parallelization_enabled(Some(true)));
        assert!(!c.set_parallelization_enabled(None));
        assert_eq!(c.parallelization, Some(bad));
        assert_eq!(c.parallelization_enabled(), None);
        assert!(c.parallelization_block_mut().is_none());

        // The loader's reading of each shape (config-loader.cts:1217-1222).
        let read = |text: &str| parse_gsd_config(text).unwrap().parallelization_enabled();
        assert_eq!(read(r#"{"parallelization": false}"#), Some(false));
        assert_eq!(
            read(r#"{"parallelization": {"enabled": false, "task_level": true}}"#),
            Some(false)
        );
        assert_eq!(
            read(r#"{"parallelization": {"max_concurrent_agents": 5}}"#),
            None
        );
        assert_eq!(read(r#"{"parallelization": {}}"#), None);
        assert_eq!(read(r#"{"parallelization": null}"#), None);
        assert_eq!(read("{}"), None);

        // A member edit on a boolean converts it losslessly (I-89l-2).
        let mut c = GsdConfig {
            parallelization: Some(ParallelizationSetting::Flag(false)),
            ..GsdConfig::default()
        };
        c.parallelization_block_mut().unwrap().task_level = Some(true);
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v.pointer("/parallelization"),
            Some(&serde_json::json!({"enabled": false, "task_level": true}))
        );
    }

    /// Quick task 261201-89m: the flat `review.*` keys are typed fields, the
    /// templated families stay in `extra`, and the whole block round-trips.
    #[test]
    fn the_promoted_review_keys_parse_and_round_trip_losslessly() {
        let input = serde_json::json!({
            "review": {
                "default_reviewers": ["codex", "claude"],
                "parallel_lanes": true,
                "ollama_host": "http://192.168.1.10:11434",
                "lm_studio_host": "http://localhost:1235",
                "llama_cpp_host": "http://localhost:8081",
                "max_prompt_tokens": 120000,
                "max_prompt_tokens_per_reviewer": {"claude": 100000, "codex": -1},
                "models": {"claude": "opus"},
                "effort": {"codex": "high"},
                "context_window_tokens": {"claude": 1000000},
                "timeouts": {"claude": 600},
                "reviewer_instances": {"a": {"cli": "x"}}
            }
        });
        let config = parse_gsd_config(&input.to_string()).expect("the fixture parses");
        let review = config.review.as_ref().expect("review block");
        assert_eq!(
            review.max_prompt_tokens,
            Some(serde_json::Number::from(120000))
        );
        assert_eq!(
            review.max_prompt_tokens_per_reviewer,
            Some(serde_json::json!({"claude": 100000, "codex": -1}))
        );
        assert_eq!(
            review.default_reviewers,
            Some(serde_json::json!(["codex", "claude"]))
        );
        assert_eq!(review.parallel_lanes, Some(true));
        assert_eq!(
            review.ollama_host.as_deref(),
            Some("http://192.168.1.10:11434")
        );
        assert_eq!(
            review.lm_studio_host.as_deref(),
            Some("http://localhost:1235")
        );
        assert_eq!(
            review.llama_cpp_host.as_deref(),
            Some("http://localhost:8081")
        );
        for family in ["models", "effort", "context_window_tokens", "timeouts"] {
            assert!(review.extra.contains_key(family), "{family} left extra");
        }
        for typed in [
            "default_reviewers",
            "max_prompt_tokens",
            "max_prompt_tokens_per_reviewer",
            "parallel_lanes",
            "ollama_host",
            "lm_studio_host",
            "llama_cpp_host",
        ] {
            assert!(!review.extra.contains_key(typed), "{typed} leaked to extra");
        }
        let again = parse_gsd_config(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(&again).unwrap(),
            serde_json::to_value(&config).unwrap()
        );
        assert_eq!(serde_json::to_value(&config).unwrap(), input);

        // Upstream's own config-set stores -1 and 1.5 (I-89m-2).
        for n in ["-1", "1.5", "0"] {
            let text = format!(r#"{{"review":{{"max_prompt_tokens":{n}}}}}"#);
            assert!(parse_gsd_config(&text).is_some(), "{n} must parse");
        }

        // No invented nested null (I-89m-14).
        let only_cap = parse_gsd_config(r#"{"review":{"max_prompt_tokens":5}}"#).unwrap();
        let text = serialize_gsd_config(&only_cap).unwrap();
        assert!(!text.contains("reviewer_instances"), "{text}");
    }

    /// Quick task 261201-89m: `refactor.*`, `security.injection_blocking` and
    /// `hooks.community` are typed fields; an unknown member stays in its
    /// block's `extra`, the retired `safety.*` keys stay in the top-level
    /// `extra`, and the whole file round-trips.
    #[test]
    fn the_refactor_security_and_community_keys_parse_and_round_trip() {
        let input = serde_json::json!({
            "refactor": {
                "trigger_enabled": true,
                "complexity_threshold": 20,
                "complexity_jump_delta": 1.5,
                "trigger_strict": false,
                "zz": 1
            },
            "security": {"injection_blocking": true, "zz": 2},
            "hooks": {"community": true},
            "safety": {"always_confirm_destructive": true}
        });
        let config = parse_gsd_config(&input.to_string()).expect("the fixture parses");
        let refactor = config.refactor.as_ref().expect("refactor block");
        assert_eq!(refactor.trigger_enabled, Some(true));
        assert_eq!(
            refactor.complexity_threshold,
            Some(serde_json::Number::from(20))
        );
        assert_eq!(
            refactor.complexity_jump_delta,
            serde_json::Number::from_f64(1.5)
        );
        assert_eq!(refactor.trigger_strict, Some(false));
        assert_eq!(refactor.extra.keys().collect::<Vec<_>>(), ["zz"]);
        let security = config.security.as_ref().expect("security block");
        assert_eq!(security.injection_blocking, Some(true));
        assert_eq!(security.extra.keys().collect::<Vec<_>>(), ["zz"]);
        assert_eq!(config.hooks.as_ref().unwrap().community, Some(true));
        assert!(config.extra.contains_key("safety"));
        assert_eq!(serde_json::to_value(&config).unwrap(), input);
        let again = parse_gsd_config(&serialize_gsd_config(&config).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(&again).unwrap(), input);

        // No invented nested null (I-89m-14).
        let only = parse_gsd_config(r#"{"hooks":{"community":true}}"#).unwrap();
        let text = serialize_gsd_config(&only).unwrap();
        assert!(!text.contains("context_warnings"), "{text}");
    }

    /// Quick task 261201-89m: the derived prompt-cap replica and the effective
    /// global cap, on the fixtures the planner measured against upstream's
    /// `review-lane plan` (the oracle test pins them again against the
    /// installed gsd-core).
    #[test]
    fn review_lane_window_caps_follow_the_declared_windows_and_overrides() {
        let caps = |text: &str| {
            let c = parse_gsd_config(text).unwrap();
            review_lane_window_caps(c.review.as_ref())
        };
        assert_eq!(
            caps("{}"),
            vec![
                ("claude", 130000),
                ("codex", 176800),
                ("kimi-code", 170393),
                ("qwen", 85196)
            ]
        );
        assert_eq!(
            caps(
                r#"{"review":{"context_window_tokens":
                    {"claude":1000000,"codex":0,"ollama":32768.9,"qwen":-5,"kimi-code":"big"}}}"#
            ),
            vec![
                ("claude", 650000),
                ("kimi-code", 170393),
                ("ollama", 21299),
                ("qwen", 85196)
            ]
        );

        let global = |text: &str| {
            review_effective_global_cap(&parse_gsd_config(text).unwrap())
                .map(|(n, src)| (n.to_string(), src))
        };
        assert_eq!(
            global(r#"{"review":{"max_prompt_tokens":120000}}"#),
            Some(("120000".into(), "review.max_prompt_tokens"))
        );
        assert_eq!(
            global(r#"{"max_prompt_tokens":9000,"review":{"max_prompt_tokens":120000}}"#),
            Some(("9000".into(), "max_prompt_tokens"))
        );
        assert_eq!(
            global(r#"{"review":{"max_prompt_tokens":0}}"#),
            Some(("0".into(), "review.max_prompt_tokens"))
        );
        assert_eq!(global("{}"), None);
    }
}
