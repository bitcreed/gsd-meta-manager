use serde::{Deserialize, Serialize};

/// Latest gsd-core release on npm at or below [`GSD_CORE_SYNCED_COMMIT`];
/// `scripts/install-conformance-oracle.sh` greps this line and installs it.
/// When syncing, re-measure all three constants against the target ref, never hand-edit: see
/// `docs/GSD-CORE-SYNC.md`.
pub const GSD_CORE_SYNCED_VERSION: &str = "1.26.0";

/// The gsd-core revision this build is synced to, as `git describe --tags --always` spells it; a
/// test checks that it contains [`GSD_CORE_SYNCED_VERSION`].
pub const GSD_CORE_SYNCED_COMMIT: &str = "v1.26.0";

/// `package.json` version at [`GSD_CORE_SYNCED_COMMIT`], the ceiling of the in-sync range;
/// README.md must name it. Named so `scripts/install-conformance-oracle.sh`'s grep for
/// [`GSD_CORE_SYNCED_VERSION`] still matches one line only.
pub const GSD_CORE_SYNCED_TREE_VERSION: &str = "1.26.0";

/// Keys without a typed field, written back on save. Every typed `Option` needs
/// `skip_serializing_if` (gsd-core lets a `null` in `defaults.json` override its default); a new
/// section needs a row in `a_section_serializes_only_the_keys_that_are_set`. `flatten` rules out
/// `deny_unknown_fields`.
pub type ExtraKeys = serde_json::Map<String, serde_json::Value>;

/// A search-provider slot: the API key itself (SECRET) or a flag overriding auto-detection. `Flag`
/// is first so a boolean never becomes a key; `Debug` is hand-written to redact the key.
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

/// Object form of `parallelization`; of its documented members gsd-core v1.24.0 reads only
/// `enabled`. No `deny_unknown_fields`: unknown members are written back.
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
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// `parallelization`: a boolean or an object with `enabled`. Other shapes (gsd-core's `config-set`
/// can store them) are kept so a save round-trips them. `Flag` is first so the catch-all never
/// takes a boolean.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brave_search: Option<ApiKeySetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firecrawl: Option<ApiKeySetting>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<FeaturesConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gates: Option<GatesConfig>,
    /// gsd-core's namespaced spellings of top-level keys: distinct JSON paths, so both are
    /// modelled, else a value would show at a path the file lacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planning: Option<PlanningConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_review: Option<PlanReviewConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planner: Option<PlannerConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tavily_search: Option<ApiKeySetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_search: Option<ApiKeySetting>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub perplexity: Option<ApiKeySetting>,
    /// gsd-core treats an unset `jina` as available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jina: Option<ApiKeySetting>,
    /// gsd-core auto-detects it from `SERPLY_API_KEY` or `$GSD_HOME/.gsd/serply_api_key` when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serply_search: Option<ApiKeySetting>,
    /// gsd-core auto-detects it from `KEENABLE_API_KEY` or `$GSD_HOME/.gsd/keenable_api_key` when
    /// unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keenable_search: Option<ApiKeySetting>,
    /// The keyless WebRouter research provider; off until true. No API key, so not an
    /// [`ApiKeySetting`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webrouter_search: Option<bool>,
    /// gsd-core's runtime selector, typed only to show and edit it: the launcher runs Claude
    /// whatever it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// gsd-core's execution-context preset: `dev`, `research` or `review`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_profile: Option<String>,
    /// Agent type to its skill entries (`{"gsd-planner": ["skills/x"]}`), shown read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_skills: Option<serde_json::Value>,
    /// Typed before `audit`, which stays the last typed field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refactor: Option<RefactorConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<SecurityConfig>,
    /// Typed before `audit`. Not in [`NULL_BARRIER_SECTIONS`]: upstream's loader has no barrier for
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autopause: Option<AutopauseConfig>,
    /// Stays the last typed field, before `extra`, so an existing `audit` block keeps its place
    /// near the end on save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audit: Option<AuditConfig>,
    /// Sections of [`NULL_BARRIER_SECTIONS`] the text set to `null`, which gsd-core reads as an
    /// inheritance barrier.
    #[serde(skip)]
    pub null_barrier_sections: Vec<String>,
    /// Dotted paths (`key`, `key.field`) the text set to `null`. gsd-core lets such a null replace
    /// the global value, so the Project view shows none there; an edit that removes a path here
    /// makes the save plan unset it.
    #[serde(skip)]
    pub explicit_nulls: Vec<String>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

impl GsdConfig {
    /// What gsd-core's loader resolves; `None` where it would use its default `true`.
    pub fn parallelization_enabled(&self) -> Option<bool> {
        match self.parallelization.as_ref()? {
            ParallelizationSetting::Flag(b) => Some(*b),
            ParallelizationSetting::Block(block) => block.enabled,
            ParallelizationSetting::Malformed(_) => None,
        }
    }

    /// The one writer for `parallelization` and `parallelization.enabled`, keeping the file's
    /// shape; `None` clears. A malformed value is never touched (returns `false`).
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

    /// Absent becomes an empty block, a boolean `b` becomes `enabled: b`; `None` for a malformed
    /// value.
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

/// gsd-core v1.23.0 reads a present non-object here as an inheritance barrier.
pub const NULL_BARRIER_SECTIONS: &[&str] = &["workflow", "git", "planning", "planner", "review"];

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct FeaturesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_learnings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_partner: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core >= 1.16.0 reads these three gates, only under mode `interactive`; older gates survive a
/// save through [`Self::extra`].
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct GatesConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_transition: Option<bool>,
    /// Read by complete-milestone.md, only under mode `interactive`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_milestone_scope: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execute_next_plan: Option<bool>,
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
    /// Sub-repo paths, shown read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_repos: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct PlanReviewConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_grounding: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_grounding_authority: Option<String>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// A wrongly typed value fails the whole parse here (gsd-core reads a non-boolean
/// `stall_detection_enabled` as `true`), so the file cannot be saved over.
/// `stall_threshold_minutes` and `stall_detect_interval_minutes` default to 10 and 5.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct PlannerConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_detection_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_threshold_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_detect_interval_minutes: Option<u32>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// `enabled` is off by default; `GSD_AUDIT=1` also enables the trail
/// (`.planning/.gsd-trace.jsonl`). A non-boolean fails the whole parse here, where gsd-core reads
/// it as off.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct AuditConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// gsd-core's opt-in complexity refactor hook. `Number` because `config-set` stores 1.5 and -3; a
/// non-boolean flag fails the whole parse.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct RefactorConfig {
    /// Activates the capability; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_enabled: Option<bool>,
    /// Per-function complexity, strictly greater (as ESLint's `complexity`); default 15.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity_threshold: Option<serde_json::Number>,
    /// Growth since the function's anchor that proposes even below the threshold; default 5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity_jump_delta: Option<serde_json::Number>,
    /// Records an untriaged proposal as an open deviation in the broken-windows
    /// ledger; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_strict: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// `injection_blocking` (default false) lets the read-injection hook halt the agent on a
/// HIGH-confidence detection instead of only logging it; it cannot block on Kimi.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct SecurityConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub injection_blocking: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// Asks a session near its context limit to pause and hand off. `Number` because `config-set`
/// stores 1.5 and 500. The `*_command` keys are honored only from the user defaults and
/// `GSD_AUTOPAUSE_<KEY>`, never from a project.
#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct AutopauseConfig {
    /// Master switch; default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Context percent (1..100) at which a pause is asked for; unset: 100 minus
    /// `hooks.context_critical_threshold`, else 75.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_position: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_last_command: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_state_freshness: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct DynamicRoutingConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_escalation: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_escalations: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalate_on_failure: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct ReviewConfig {
    /// Shape varies (count or list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer_instances: Option<serde_json::Value>,
    /// Default reviewers of a no-flag `/gsd-review`; unset means all detected. A list, shown
    /// read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reviewers: Option<serde_json::Value>,
    /// A lane whose prompt exceeds the cap is refused, not trimmed; 0 turns the cap off. `Number`
    /// because `config-set` stores -1 and 1.5.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prompt_tokens: Option<serde_json::Number>,
    /// Per reviewer slug: -1 inherits the global cap, 0 means none. Shown read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_prompt_tokens_per_reviewer: Option<serde_json::Value>,
    /// Default false: dispatches independent reviewer lanes concurrently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel_lanes: Option<bool>,
    /// Default `http://localhost:11434`; the review prompt is SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ollama_host: Option<String>,
    /// Default `http://localhost:1234`; the review prompt is SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lm_studio_host: Option<String>,
    /// Default `http://localhost:8080`; the review prompt is SENT to this URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llama_cpp_host: Option<String>,
    /// Also carries the `review.models.<cli>`, `review.effort.<slug>`,
    /// `review.context_window_tokens.<slug>` and `review.timeouts.<slug>` families, deliberately
    /// without typed rows.
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// Fraction of a lane's context window a derived prompt cap allows (gsd-core's
/// `CONTEXT_WINDOW_HEADROOM`).
pub const REVIEW_CONTEXT_WINDOW_HEADROOM: f64 = 0.65;

/// gsd-core v1.24.0's prompt-fed lanes and their `contextWindowTokens`, in slug order; `coderabbit`
/// takes no prompt, third-party lanes are not modelled. Pinned against upstream in
/// `tests/config_set_roundtrip.rs`.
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

/// Upstream's `context-window` cap rung, `floor(window * 0.65)`. A
/// `review.context_window_tokens.<slug>` of 0 removes the cap, a positive one replaces the window,
/// anything else is ignored.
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

/// The flat `max_prompt_tokens` wins over `review.max_prompt_tokens`, as upstream's
/// `CONFIG_KEY_ALIASES` does, though `config-set` refuses the flat spelling.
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
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

/// Allowed capability hosts: `null` permits any, `[]` blocks all. gsd-core fails closed on other
/// shapes, which are kept so a save round-trips them. `Hosts` is first so the catch-all never takes
/// an array.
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

/// With `#[serde(default)]`: absent is `None`, `null` is `Some(None)`, a value `Some(Some(..))`.
fn some_even_if_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct CapabilitiesConfig {
    /// Absent, explicit `null` and a value differ; read-only in the TUI.
    #[serde(
        default,
        deserialize_with = "some_even_if_null",
        skip_serializing_if = "Option::is_none"
    )]
    pub strict_known_registries: Option<Option<RegistryAllowlist>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_tag: Option<bool>,
    /// Milliseconds per hook-running SDK commit. `Number` keeps hand-edited out-of-range or
    /// fractional values (upstream warns and uses 30000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_timeout_ms: Option<serde_json::Number>,
    /// `single` (default) or `per_repo`; gsd-core reads anything else as `single`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_tagging: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_default_branch_commits: Option<bool>,
    /// Shown read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protected_branches: Option<serde_json::Value>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact_content: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hint_routing: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_prune_state: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_command: Option<String>,
    /// A list of `{ paths, depth }` rules, shown read-only.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_interaction_capture: Option<bool>,
    /// Opt-in for dispatching a plan with `executor_runtime:` to another runtime's CLI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_runtime_execution: Option<bool>,
    /// Opt-in behavior-verifier step before UAT on UI phases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_verify: Option<bool>,
    /// Widens `deep_verify` to every phase; no effect without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deep_verify_all_phases: Option<bool>,
    /// Opt-in: consults the session advisor before the verify and ship review gates, sending the
    /// transcript to the advisor model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisor_prefilter: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct HooksConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_warnings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_guard: Option<bool>,
    /// The three opt-in community hooks (STATE.md head at session start, Conventional Commit check,
    /// phase-boundary reminder); default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_warning_threshold: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_critical_threshold: Option<u32>,
    /// Committed files (repo-relative) that the secret-read guard lets agents read. Shown
    /// read-only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_read_exempt: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

#[derive(Debug, Deserialize, Serialize, Clone, Default)]
pub struct IntelConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
    #[serde(flatten)]
    pub extra: ExtraKeys,
}

pub fn parse_gsd_config(content: &str) -> Option<GsdConfig> {
    parse_or_summary(content).ok()
}

/// [`parse_gsd_config`] with the [`parse_error_summary`] of text that does not parse.
fn parse_or_summary(content: &str) -> Result<GsdConfig, String> {
    match serde_json::from_str::<GsdConfig>(content) {
        Ok(mut config) => {
            // A second, value-level parse records explicit nulls, which `Option` cannot tell from
            // absent keys; the typed parse gives line/column errors.
            if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(content) {
                config.null_barrier_sections = NULL_BARRIER_SECTIONS
                    .iter()
                    .filter(|name| map.get(**name).is_some_and(serde_json::Value::is_null))
                    .map(|name| (*name).to_string())
                    .collect();
                // Two levels deep, the depth of every typed global-layer row.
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
            // NEVER log serde's Display: it quotes the offending value, which can be an API key.
            let summary = parse_error_summary(&e);
            tracing::warn!("Failed to parse config.json: {summary}");
            Err(summary)
        }
    }
}

/// Category, line and column only: the error's `Display` quotes the offending value.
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

/// For tests: a save sends gsd-tools only what changed. Adds no key the file lacked; with unset
/// barrier nulls the keys come out sorted.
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

/// gsd-core's `GLOBAL_DEFAULTS_RESOLUTION_KEYS` (v1.26.0), merged per key from
/// `$GSD_HOME/.gsd/defaults.json` beneath a project. A global `parallelization` that is neither
/// boolean nor object is ignored there.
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

/// gsd-core's `CONFIG_KEY_ALIASES` as `(flat key, section, field)`.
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

/// Port of gsd-core's `honorsGlobalDefaults`: does `$GSD_HOME/.gsd/defaults.json` fill this dotted
/// key into a project? `runtime` never does; `git.*` and other unlisted keys are project-scoped.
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

/// Whether gsd-core's loader merges this path's whole family from the global defaults: unaliased
/// top-level names except `planning` and `runtime`. Aliased nested spellings are the typed rows'
/// business.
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

/// Port of gsd-core's `_deepMergeConfig`: what of `global` survives beneath `project`. Project
/// members win (arrays never concatenate), global nulls are dropped, and a global array beneath a
/// project object reads as index members. Upstream's skip of `__proto__`-like keys is not ported.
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

pub const GSD_HOME_ENV: &str = "GSD_HOME";

/// `$GSD_HOME/.gsd/defaults.json`; the env-reading wrapper over [`user_defaults_path_from`], which
/// tests use.
pub fn user_defaults_path() -> Option<std::path::PathBuf> {
    user_defaults_path_from(
        std::env::var_os(GSD_HOME_ENV).as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// gsd-core's rule, `process.env.GSD_HOME || os.homedir()`: a non-empty `GSD_HOME`, used verbatim
/// (normalizing could make the two disagree on the live file), else `$HOME` (no passwd lookup,
/// unlike upstream).
pub fn resolve_gsd_home_from(
    gsd_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    gsd_home
        .filter(|g| !g.is_empty())
        .or(home)
        .map(std::path::PathBuf::from)
}

fn user_defaults_path_from(
    gsd_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    let mut p = resolve_gsd_home_from(gsd_home, home)?;
    p.push(".gsd");
    p.push("defaults.json");
    Some(p)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const CONFIG_READ_CAP: u64 = 4 * 1024 * 1024;

/// A project may plant anything here: `O_NONBLOCK` so a FIFO cannot hang the open, a regular-file
/// check on the handle, at most `cap` bytes. Links are followed: a user can keep the file
/// elsewhere.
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

/// `Ok(None)` only for a missing file. The error reads on from the file's name and never holds a
/// value from the file, which can be an API key.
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
        let config3 = parse_gsd_config(r#"{"graphify": {"enabled": true}}"#).unwrap();
        assert!(config3.graphify.as_ref().unwrap().graph_path.is_none());
    }

    fn saved_value(text: &str) -> serde_json::Value {
        let config = parse_gsd_config(text).expect("parses");
        serde_json::from_str(&serialize_gsd_config(&config).unwrap()).unwrap()
    }

    /// gsd-core reads a `null` section as an inheritance barrier, so a save must never invent one.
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
        // One key set alone: the unset fields must not be written as null.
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
        assert_eq!(b(json!({"a":1}), json!(null)), None);
        assert_eq!(b(json!({"a":1}), json!("opus")), None);
        assert_eq!(b(json!({"a":1}), json!({"a":2})), None);
    }

    /// Expected values come from gsd-core v1.24.0's `loadConfig` on scratch configs.
    #[test]
    fn global_members_beneath_spreads_a_global_array_like_deep_merge_config() {
        use serde_json::json;
        let b = |g: serde_json::Value, p: serde_json::Value| global_members_beneath(&g, &p);
        assert_eq!(
            b(json!(["a", "b"]), json!({"x":1})),
            Some(json!({"0":"a","1":"b"}))
        );
        // The project's index key wins.
        assert_eq!(
            b(json!(["a", "b"]), json!({"0":"z"})),
            Some(json!({"1":"b"}))
        );
        // An empty array keeps nothing.
        assert_eq!(b(json!([]), json!({"x":1})), None);
        // The null element is left out.
        assert_eq!(
            b(json!([null, "b"]), json!({"x":1})),
            Some(json!({"1":"b"}))
        );
        // A string is never spread.
        assert_eq!(b(json!("ab"), json!({"x":1})), None);
        assert_eq!(b(json!(5), json!({"x":1})), None);
        assert_eq!(
            b(
                json!({"agent_overrides":["lo","hi"]}),
                json!({"agent_overrides":{"gsd-planner":"max"}})
            ),
            Some(json!({"agent_overrides":{"0":"lo","1":"hi"}}))
        );
        assert_eq!(
            b(json!([{"a":1},"s"]), json!({"0":{"b":2}})),
            Some(json!({"0":{"a":1},"1":"s"}))
        );
        assert_eq!(
            b(
                json!({"gsd-planner":["g1","g2"]}),
                json!({"gsd-planner":{"k":"v"}})
            ),
            Some(json!({"gsd-planner":{"0":"g1","1":"g2"}}))
        );
        // A project array replaces.
        assert_eq!(b(json!(["a"]), json!(["z"])), None);
        assert_eq!(b(json!(["a"]), json!({"0":["z"]})), None);
    }

    /// `explicit_nulls` is for display only.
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

    /// The families `_globalDefaultsLayer` copies whole.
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

    /// Unmodelled keys must survive. Byte equality of two serialisations, because a key spot-check
    /// passes a writer that mangles the value.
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

        // gsd-core reads a string "true" as off; refusing the parse means the file cannot be saved
        // over.
        assert!(
            parse_gsd_config(r#"{"audit":{"enabled":"true"}}"#).is_none(),
            "a non-boolean audit.enabled became lenient — make that deliberate"
        );
    }

    /// Retired `gates.*` and `safety.*` keys of an older file must survive a save with their
    /// values.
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

    /// The round trip is the point: a key that parses but saves differently can be read and not
    /// saved.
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

    /// An untouched project's config must not gain invented defaults.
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
        // Namespaced spellings are distinct paths from the top-level ones.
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

    /// Saving an untouched project must not invent sections gsd-core never saw.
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

    /// The baseline must be measured: a placeholder is worse than no constant.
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

        // `relation_to_synced` `.expect()`s both to parse.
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

    /// A string in a provider slot is the API key and must not fail the parse.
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

        // Hand-edited out-of-range or fractional values are kept.
        for raw in ["1.5", "0", "-1", "3600001"] {
            let c = parse_gsd_config(&format!(r#"{{"git":{{"commit_timeout_ms":{raw}}}}}"#))
                .unwrap_or_else(|| panic!("commit_timeout_ms {raw} did not parse"));
            assert!(c.git.unwrap().commit_timeout_ms.is_some());
        }
        let c = parse_gsd_config(r#"{"autopause":{"threshold_used_pct":500}}"#).unwrap();
        assert!(c.autopause.unwrap().threshold_used_pct.is_some());

        // A wrongly typed value fails the whole parse.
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

    /// Logging serde's Display would put a mistyped secret in the log file.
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

        // The loader's reading of each shape.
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

        // A member edit on a boolean converts it losslessly.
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

        // Upstream's own `config-set` stores -1 and 1.5.
        for n in ["-1", "1.5", "0"] {
            let text = format!(r#"{{"review":{{"max_prompt_tokens":{n}}}}}"#);
            assert!(parse_gsd_config(&text).is_some(), "{n} must parse");
        }

        // No invented nested null.
        let only_cap = parse_gsd_config(r#"{"review":{"max_prompt_tokens":5}}"#).unwrap();
        let text = serialize_gsd_config(&only_cap).unwrap();
        assert!(!text.contains("reviewer_instances"), "{text}");
    }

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

        // No invented nested null.
        let only = parse_gsd_config(r#"{"hooks":{"community":true}}"#).unwrap();
        let text = serialize_gsd_config(&only).unwrap();
        assert!(!text.contains("context_warnings"), "{text}");
    }

    /// Fixtures measured against upstream's `review-lane plan`.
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
