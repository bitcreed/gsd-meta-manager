use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// The registry schema version this build writes.
///
/// **Version 2 means one thing and only one thing: a registry entry may carry a
/// [`DriverOptIn`] record.** A version 1 `config.json` — every config any
/// pre-Phase-17 binary ever wrote — loads unchanged, because
/// [`RegisteredProject::driver_opt_in`] is `#[serde(default)]` and the default is
/// `None`.
///
/// `Config::version` deliberately has **no** `#[serde(default)]`: a config
/// lacking the field already fails to parse today. That is the existing
/// schema-version discipline, and relaxing it here would be an unrelated
/// behaviour change smuggled in under a migration (D-15).
pub const CONFIG_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub version: u32,
    pub projects: HashMap<String, RegisteredProject>,
    #[serde(default)]
    pub preferences: Preferences,
    /// Every top-level key this build does not model, for the reason
    /// [`RegisteredProject::extra`] gives.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct RegisteredProject {
    pub path: PathBuf,
    pub added: String,
    /// The user's driver opt-in, or `None` for a project that may only be read.
    ///
    /// `#[serde(default)]` — the first serde attribute on this struct — makes
    /// every pre-Phase-17 `config.json` load unchanged, with every project
    /// coming back not-opted-in.
    ///
    /// Adding this field breaks the struct literals in `src/registry.rs`, and
    /// **that breakage is the feature**: the discovery path
    /// (`auto_register_from_sessions`) must now write `None` explicitly, so a
    /// compile error — not a code review — is what proves discovery can never
    /// silently enrol a project into being driven (D-14, D-15).
    #[serde(default)]
    pub driver_opt_in: Option<DriverOptIn>,
    /// Every field of this entry that this build does not model.
    ///
    /// The same tolerance technique the (since deleted) journal record reader used
    /// (`src/journal/reader.rs:196-211`), applied to a file **two binary
    /// versions may share**. Without it, a v1.6 binary loading a config written
    /// by a v2.1 binary and then saving it would silently delete every field it
    /// had never heard of — a destructive rewrite by omission, and precisely
    /// what D-15 forbids. A downgrade must preserve, never delete.
    ///
    /// `#[serde(flatten)]` supplies the default-when-absent semantics for free:
    /// an entry with no unknown fields deserialises to an empty map and
    /// serialises back to nothing at all. That is asserted by
    /// `a_config_written_by_a_newer_binary_keeps_its_unknown_fields_and_its_version`
    /// rather than assumed.
    ///
    /// **The legacy `runtime` key lives in here** ([`RUNTIME_KEY`]). It selects
    /// nothing since the Phase 28 launcher (Claude only), is not validated, and is
    /// written back unchanged, so an old config loads and round-trips (quick
    /// 261029-1dp removed the typed `AgentRuntime` accessor, which had no caller).
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The manager-config key naming a project's agent runtime.
pub const RUNTIME_KEY: &str = "runtime";

/// The manager-config preference naming the default agent runtime.
pub const DEFAULT_RUNTIME_KEY: &str = "default_runtime";

impl RegisteredProject {
    /// The hosts the driver's CONNECT egress proxy may reach for this project
    /// (28.1, D-07): the `projects.<alias>.driver.egress` key expanded to a host list.
    ///
    /// `{"presets": [...], "hosts": [...]}`: each preset in [`EGRESS_PRESETS`] expands
    /// to its hosts, in the order named, then the free-form hosts; every host is
    /// lowercased and the first occurrence is kept. An absent key (or `driver: {}`) is
    /// an EMPTY list: the default is no CONNECT egress at all and no preset is implied.
    ///
    /// An unknown preset, a non-string entry, a host that is not a plain DNS name (a
    /// scheme, port, path, wildcard, IP literal, a single label) or the inference host
    /// is an [`EgressConfigError`] naming the entry, never a silent default. The key
    /// lives in the flattened `extra` map like `runtime()`, so a typo is a refusal at
    /// drive time and the key round-trips through a load-and-save untouched
    /// `[inferred — audit]`.
    pub fn driver_egress_allowlist(&self) -> Result<Vec<String>, EgressConfigError> {
        let Some(driver) = self.extra.get(DRIVER_KEY) else {
            return Ok(Vec::new());
        };
        let driver = driver
            .as_object()
            .ok_or_else(|| EgressConfigError::new("`driver` must be an object"))?;
        let Some(egress) = driver.get(EGRESS_SUBKEY) else {
            return Ok(Vec::new());
        };
        let egress = egress
            .as_object()
            .ok_or_else(|| EgressConfigError::new("`driver.egress` must be an object"))?;

        let mut hosts: Vec<String> = Vec::new();
        let mut push = |host: String| {
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        };
        for entry in egress_entries(egress.get("presets"), "presets")? {
            let name = entry
                .as_str()
                .ok_or_else(|| EgressConfigError::new(format!("preset {entry} is not a string")))?;
            let (_, preset_hosts) = EGRESS_PRESETS
                .iter()
                .find(|(preset, _)| *preset == name)
                .ok_or_else(|| {
                    let known: Vec<&str> = EGRESS_PRESETS.iter().map(|(p, _)| *p).collect();
                    EgressConfigError::new(format!(
                        "unknown egress preset {name:?}; the presets are {}",
                        known.join(", ")
                    ))
                })?;
            for host in *preset_hosts {
                push((*host).to_owned());
            }
        }
        for entry in egress_entries(egress.get("hosts"), "hosts")? {
            let raw = entry
                .as_str()
                .ok_or_else(|| EgressConfigError::new(format!("host {entry} is not a string")))?;
            push(validate_egress_host(raw)?);
        }
        Ok(hosts)
    }
}

/// The manager-config key holding a project's driver settings (28.1, D-07):
/// `projects.<alias>.driver.egress`.
pub const DRIVER_KEY: &str = "driver";

/// The key under [`DRIVER_KEY`] holding the egress allowlist.
const EGRESS_SUBKEY: &str = "egress";

/// The inference host: reached only through the inference proxy, never CONNECT.
const INFERENCE_HOST: &str = "api.anthropic.com";

/// The named egress presets an operator may opt a project into (CONTEXT D-07), in the
/// order they are documented. Nothing here is implied: the default allowlist is empty.
pub const EGRESS_PRESETS: &[(&str, &[&str])] = &[
    (
        "rust",
        &["index.crates.io", "static.crates.io", "crates.io"],
    ),
    (
        "github-read",
        &[
            "github.com",
            "codeload.github.com",
            "objects.githubusercontent.com",
        ],
    ),
    ("npm", &["registry.npmjs.org"]),
    ("python", &["pypi.org", "files.pythonhosted.org"]),
];

/// Why `projects.<alias>.driver.egress` was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressConfigError {
    /// What was wrong, naming the offending entry.
    pub detail: String,
}

impl EgressConfigError {
    fn new(detail: impl Into<String>) -> Self {
        EgressConfigError {
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for EgressConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "driver.egress: {}", self.detail)
    }
}

impl std::error::Error for EgressConfigError {}

/// The array behind `presets` / `hosts`: absent is empty, a non-array is an error.
fn egress_entries<'a>(
    value: Option<&'a Value>,
    key: &str,
) -> Result<&'a [Value], EgressConfigError> {
    match value {
        None => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(other) => Err(EgressConfigError::new(format!(
            "`{key}` must be an array of strings, got {other}"
        ))),
    }
}

/// One free-form egress host, lowercased: a plain DNS name of at least two
/// `a-z0-9-` labels (no label starting or ending with `-`), at most 253 characters,
/// whose last label is not all digits (that would be an IP literal), and not the
/// inference host.
fn validate_egress_host(raw: &str) -> Result<String, EgressConfigError> {
    let host = raw.to_ascii_lowercase();
    let bad = |why: &str| EgressConfigError::new(format!("host {raw:?} {why}"));
    if host.is_empty() || host.len() > 253 {
        return Err(bad("must be 1 to 253 characters"));
    }
    if host == INFERENCE_HOST {
        return Err(bad(
            "is the inference host, which is reached only through the inference proxy",
        ));
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return Err(bad("must be a dotted DNS name with at least two labels"));
    }
    for label in &labels {
        let chars_ok = !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !chars_ok || label.starts_with('-') || label.ends_with('-') {
            return Err(bad(
                "must be a plain host name (no scheme, port, path, wildcard or IP literal)",
            ));
        }
    }
    if labels
        .last()
        .is_some_and(|tld| tld.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(bad("is an IP literal, not a host name"));
    }
    Ok(host)
}

/// The user's deliberate designation of a project as drivable (D-14).
///
/// **A record, not a `bool`**, for three reasons and none of them is style:
///
/// 1. A bare `bool` on a registry entry is the wrong answer outright — it makes
///    "may be driven" indistinguishable from "was registered".
/// 2. A record cannot be accidentally true. `Some(record)` requires deliberate
///    construction; a defaulted `false` flipping to `true` has no analogue.
/// 3. Phase 21 re-confirms the opt-in when a disclosed file drifts, and adding
///    the digest later would be a second migration of a user-owned file.
///
/// **Phase 21 is that phase, and it has landed.** The record now carries
/// [`DriverOptIn::prompt_inputs`] — the files whose bytes can reach a model
/// prompt, each with a `sha256:` digest. The digests are recorded at opt-in, and
/// nothing on the launcher path compares them, because
/// `registry::check_prompt_input_drift` has no caller in this build (its one
/// caller, the legacy executor gate, went in Phase 31). Reason 3 above paid off exactly as intended: no user's `config.json`
/// needed a migration, because the record was already a struct.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct DriverOptIn {
    /// RFC3339 UTC at **second** precision.
    ///
    /// Produced by `chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs,
    /// true)` — the same call the legacy journal run used, deliberately not
    /// `registry.rs`'s bare `to_rfc3339()`, so an opt-in stamp and a run's
    /// `ended_at` compare directly without normalising.
    pub opted_in_at: String,
    /// **Legacy.** A digest of the project's `CLAUDE.md` as it stood at opt-in
    /// time, written by Phase 17 and Phase 19 binaries.
    ///
    /// **Nothing writes this any more** — Phase 21 superseded it with
    /// [`DriverOptIn::prompt_inputs`], which covers `CLAUDE.md` *and* the other
    /// files whose bytes can reach a prompt, and does so with a digest that is
    /// a security control rather than an FNV-1a fingerprint that says in its own
    /// documentation that it is not one (C-4).
    ///
    /// It is **kept, not removed**, and that is the whole reason no user needs a
    /// migration: an older binary that loads and re-saves this file still finds
    /// the field it expects. Nothing reads it as an integrity check — a record
    /// carrying only this key has an empty `prompt_inputs`, and an empty
    /// `prompt_inputs` re-confirms (the retired executor gate only).
    pub claude_md_digest: Option<String>,
    /// The files whose bytes can reach a model prompt, each with the digest it
    /// had when the user opted in.
    ///
    /// **The safe reading is one reading for five different states.** An absent
    /// list, an entry that does not parse, an entry whose digest prefix names a
    /// hash family this binary does not compute, an entry whose digest no longer
    /// matches the file on disk, and an entry for a file that has appeared or
    /// vanished since opt-in **all mean the same thing: re-confirm** (the retired
    /// executor gate only; no gate on the launcher path acts on it). That is
    /// deliberate: a gate with one answer for every unclear state has no unclear
    /// state left to get wrong.
    ///
    /// `#[serde(default)]` so every pre-Phase-21 `config.json` loads unchanged,
    /// coming back with an empty list — which re-confirmed (the retired executor gate only), which was correct: a
    /// record written before this field existed never disclosed anything to the
    /// user, so it cannot stand as an informed approval of what reaches a prompt.
    #[serde(default)]
    pub prompt_inputs: Vec<PromptInput>,
    /// Every field of this record that this build does not model.
    ///
    /// **The same technique as [`RegisteredProject::extra`], and it belongs here
    /// for a reason that was measured rather than assumed.** That flatten sits
    /// on the *enclosing* struct, and a second sits on [`Preferences`] — but
    /// until Phase 21 there was none here, so a key nested inside
    /// `driver_opt_in` was silently deleted by a load-and-save while a key one
    /// level up survived. A probe against the real `load_config`/`save_config`
    /// confirmed it: entry-level unknown survived, nested unknown did not.
    ///
    /// That made T-21-20's stated mitigation — "the existing flatten-preservation
    /// posture" — a paper mitigation at this nesting level, and it would have
    /// left `prompt_inputs` deletable by any older binary that merely opened the
    /// config.
    ///
    /// **The failure mode was fail-safe, not a vulnerability**, and the
    /// distinction is worth keeping: a deleted `prompt_inputs` reads as absent,
    /// absent re-confirmed (the retired executor gate only), so the cost was a spurious re-confirmation after a
    /// version downgrade rather than a silent approval. It is fixed anyway,
    /// because "annoying" is not a reason to leave a user-owned file lossy.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    /// Legacy: a push namespace of an older version. Kept so that an old config loads
    /// and round-trips; nothing reads it. Every run pushes to its own branch under
    /// `refs/heads/gsd-auto/<alias>/` (`launcher::push::dest_ref`).
    #[serde(default)]
    pub branch_namespace: Option<String>,
    /// Where this project's driven runs get their git credential (D-18).
    ///
    /// `None` — the default — means **no credential**, which means every push
    /// fails closed with a legible reason. See [`CredentialSource`] for why
    /// there is deliberately no ambient fallback.
    #[serde(default)]
    pub credential: Option<CredentialSource>,
    /// How many pull requests a driven run of this project may open in a
    /// rolling 24 hours, or `None` for
    /// `envelope::policy::DEFAULT_PR_CAP_PER_24H`.
    ///
    /// `Option<u32>` rather than a `#[serde(default = "…")] u32` on purpose:
    /// every envelope default is decided in exactly one function (D-30), and a
    /// serde default here would be a second place a cap is chosen.
    #[serde(default)]
    pub pr_cap_per_24h: Option<u32>,
    /// How many pull requests a single driven run may open, or `None` for
    /// `envelope::policy::DEFAULT_PR_CAP_PER_RUN`. Same `Option` argument as
    /// [`DriverOptIn::pr_cap_per_24h`].
    #[serde(default)]
    pub pr_cap_per_run: Option<u32>,
}

/// One file whose bytes can reach a model prompt, and its digest at opt-in time.
///
/// **A path plus a digest, and nothing about *which* prompt profile reads it.**
/// The profile attribution is owned by
/// [`crate::registry::DISCLOSED_PROMPT_INPUTS`] in code, not recorded here, and
/// that split is deliberate: which files a build actually feeds to a model is a
/// fact about the build, so storing it in a user-owned file would let a stale
/// record disagree with the binary about what it does. The *list* is recorded —
/// so the disclosure the user approved is what gets rendered back — while the
/// label describing each entry comes from the code that does the reading.
///
/// An entry is one project-relative file, or the one templated entry
/// [`crate::registry::KEYED_HANDOFF_FAMILY`] whose digest covers every
/// per-session handoff the state reader reads (quick task 261201-89h).
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct PromptInput {
    /// The file's path **relative to the project root** — `CLAUDE.md`,
    /// `.planning/STATE.md` — or the one templated entry for the per-session
    /// handoff family (`.planning/HANDOFF.<key>.json`), whose digest covers every
    /// member the state reader reads. Relative rather than absolute so a record
    /// survives the project being moved or the config being synced between
    /// machines.
    pub path: String,
    /// The `sha256:`-prefixed digest of the file's bytes at opt-in time, or
    /// `None` for a file that **did not exist** then.
    ///
    /// `None` is a recorded fact, not a missing one, and conflating the two
    /// would open the hole this field exists to close: if an absent file were
    /// simply left out of the list, a `CLAUDE.md` that appears *after* opt-in
    /// would have reached the retired executor's prompt with no digest to contradict
    /// and no re-confirmation. Recorded as `None`, its later appearance is a mismatch
    /// like any other, and mismatches re-confirm.
    pub digest: Option<String>,
    /// Every field of this entry that this build does not model.
    ///
    /// See [`DriverOptIn::extra`] — same technique, same reason, and applied
    /// here rather than only one level up because this struct lives in the same
    /// user-owned, version-shared file and would otherwise reproduce that exact
    /// bug one level deeper.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Where a driven run's git credential comes from (D-18).
///
/// Exactly two variants, and **the absent third one is the decision**: there is
/// deliberately no literal-token variant. `config.json` lives in the registry
/// next to project paths, is written with ordinary file permissions, and is the
/// kind of file that gets synced, backed up and pasted into a bug report. It has
/// no protection posture at all, so it is not a secret store and this type will
/// not pretend otherwise by offering a field that invites one.
///
/// **The default is no credential, and no credential means every push fails
/// closed with a legible reason.** There is no ambient fallback, and that
/// absence is the requirement rather than an omission: SAFE-05 says a driven run
/// must not inherit the user's credentials, and "unconfigured" silently meaning
/// "the user's credentials" is the exact failure it names. A project with no
/// configured credential can still be driven, can read and can commit; it cannot
/// push, and it says so up front rather than at minute 90.
///
/// Tagged (`{"source": "env", …}`) so the JSON is self-describing — a registry
/// file two binary versions may share should not need a schema to be read.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum CredentialSource {
    /// Read the token from a named environment variable of the TUI's own
    /// process.
    Env {
        /// The variable **name**. The value is never stored here, and never
        /// written anywhere by this build.
        var: String,
    },
    /// Run a command and read the token from its stdout — `gh auth token`,
    /// `pass show …`, `op read …`.
    Command {
        /// argv, **never a shell string**. The same rule
        /// the agent spawn follows: with no
        /// shell in the path, a value containing a flag-shaped token or a `;`
        /// cannot become a second command.
        argv: Vec<String>,
    },
}

#[derive(Debug, Serialize, Deserialize, Default, Clone)]
pub struct HooksConfig {
    pub pre_create: Option<String>,
    pub post_create: Option<String>,
    /// Every hook this build does not model, for the reason
    /// [`RegisteredProject::extra`] gives.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The default number of driver processes that may run at once: **1**.
///
/// A free function rather than a literal because `#[serde(default = "…")]` needs
/// one, and because the value has a reason that belongs next to it — see
/// [`Preferences::driver_max_concurrent`].
fn default_driver_max_concurrent() -> usize {
    1
}

/// Mouse capture is ON unless the user says otherwise (quick 260926-dyf, D-06):
/// an absent key, like a missing file, must still give the mouse-driven TUI.
fn default_mouse() -> bool {
    true
}

/// **`Default` is deliberately NOT derived on this struct.**
///
/// A derived `Default` would yield `usize::default()` for
/// [`Preferences::driver_max_concurrent`], which is `0`, which means "no run may
/// ever start" — a silent, total denial of service dressed up as a default. This
/// is the one place D-18's "almost free" costs more than a field, and the
/// two-armed test
/// `driver_max_concurrent_defaults_to_one_from_default_and_from_empty_json`
/// exists to fail on the derived version.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Preferences {
    #[serde(default)]
    pub hooks: HooksConfig,
    #[serde(default)]
    pub gsd_integration: bool,
    /// How many driver processes may run concurrently across the whole fleet.
    ///
    /// **The fleet dimension enters v2.0 as a count, never as a second run
    /// identity (D-18).** One driver per project is what makes the kill switch
    /// simple — one pgid, one project, one run record — and fleet-level driving
    /// is deferred past v2.0. What Phase 20 will actually want is a global
    /// concurrency cap, and this field is its seam.
    ///
    /// The default is **1** because the 5h/7d Claude quota is shared across every
    /// surface the user has: N concurrently driven projects burn it N times over
    /// (PITFALLS:329). Phase 20 inherits a working cap instead of building one.
    ///
    /// **Enforcement is not here.** The count is compared against live runs at
    /// the spawn seam in plan 17-05; this plan ships the preference and its
    /// default, so nobody should look for the policy in this file.
    #[serde(default = "default_driver_max_concurrent")]
    pub driver_max_concurrent: usize,
    /// The startup default for terminal mouse capture (quick 260926-dyf, D-06).
    ///
    /// `M` toggles capture at runtime on the dashboard and in the detail view,
    /// and the toggle is **never written back** here. While capture is on, the
    /// terminal's own text selection needs Shift+drag (terminal-dependent).
    #[serde(default = "default_mouse")]
    pub mouse: bool,
    /// Every preference this build does not model.
    ///
    /// See [`RegisteredProject::extra`] — same technique, same reason, same
    /// shared-file hazard.
    ///
    /// **The legacy `default_runtime` key lives in here** ([`DEFAULT_RUNTIME_KEY`]):
    /// kept and written back unchanged, it selects nothing and is not validated,
    /// like the entry's `runtime` key.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Preferences {
    /// Whether the push step may open a pull request after a push
    /// (`preferences.driver.open_pr`, D-26).
    ///
    /// **Off unless the key is a real JSON `true`:** an absent key, `false`, a string
    /// (`"true"`), a number or a misplaced key all read `false`, because opening a
    /// pull request on a remote is the act the user has to ask for. The key lives in
    /// the flattened [`Preferences::extra`] map like `default_runtime`, so it
    /// round-trips through a load-and-save untouched `[inferred — audit]`.
    pub fn driver_open_pr(&self) -> bool {
        self.extra
            .get("driver")
            .and_then(|driver| driver.get("open_pr"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

impl Preferences {
    /// How many days an owner item may sit before the inbox marks it stale
    /// (`preferences.owner.stale_days`, Phase 34 D-13).
    ///
    /// Read from the flattened [`Preferences::extra`] map like
    /// [`Preferences::driver_open_pr`], so it round-trips through a load-and-save
    /// untouched. An absent key or a non-integer reads the default of 30;
    /// any integer is clamped to `1..=3650`.
    pub fn owner_stale_days(&self) -> u32 {
        const DEFAULT: u32 = 30;
        self.extra
            .get("owner")
            .and_then(|owner| owner.get("stale_days"))
            .and_then(Value::as_i64)
            .map_or(DEFAULT, |days| days.clamp(1, 3650) as u32)
    }

    /// How many days old the newest part of an owner entry may be before the inbox
    /// folds it into the `Stale:` line (`preferences.owner.fold_days`, Phase 38
    /// D-09). Folded work stays in every total.
    ///
    /// Read like [`Preferences::owner_stale_days`]: an absent key or a non-integer
    /// reads the default of 90, any integer is clamped to `1..=3650`.
    pub fn owner_fold_days(&self) -> u32 {
        const DEFAULT: u32 = 90;
        self.extra
            .get("owner")
            .and_then(|owner| owner.get("fold_days"))
            .and_then(Value::as_i64)
            .map_or(DEFAULT, |days| days.clamp(1, 3650) as u32)
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            hooks: HooksConfig::default(),
            gsd_integration: false,
            driver_max_concurrent: default_driver_max_concurrent(),
            mouse: default_mouse(),
            extra: Map::new(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from(".config"))
            .join("gsd-meta-manager")
            .join("config.json")
    }

    pub fn new() -> Self {
        Config {
            version: CONFIG_SCHEMA_VERSION,
            projects: HashMap::new(),
            preferences: Preferences::default(),
            extra: Map::new(),
        }
    }

    /// [`RegisteredProject::driver_egress_allowlist`] of the project `alias`; an alias that
    /// is not registered has no egress. The error names the place in the config, and it is
    /// not escaped for a terminal.
    pub fn egress_allowlist_for(&self, alias: &str) -> Result<Vec<String>, String> {
        let Some(project) = self.projects.get(alias) else {
            return Ok(Vec::new());
        };
        project
            .driver_egress_allowlist()
            .map_err(|error| format!("projects.{alias}.{error}"))
    }
}

/// Bring a freshly parsed config up to [`CONFIG_SCHEMA_VERSION`] **in memory**.
///
/// The shape is the v1.6 QUEUE relocation's: a **read-side fallback** plus a
/// **write-side one-shot**, and no destructive rewrite of a file an older binary
/// might still be reading (`src/state_reader/queue_md.rs:189-230`). The write
/// side needs no code at all — `migrate` has already set `version` in memory, so
/// the next ordinary [`save_config`] stamps the file as a side effect of a save
/// the user was making anyway.
///
/// Three rules, in this order:
///
/// 1. `version < CONFIG_SCHEMA_VERSION` → set `version = CONFIG_SCHEMA_VERSION`
///    and **change nothing else**. Every `driver_opt_in` is already `None`,
///    because `#[serde(default)]` produced it, and **that is the entire
///    migration**: an old config has no opted-in project and must not acquire one
///    by being read. Silent enrollment is the single failure FEATURES:236 names
///    as *"invisible until the agent has already committed"*, so a byte-for-byte
///    literal fixture asserts it rather than this comment claiming it.
/// 2. `version > CONFIG_SCHEMA_VERSION` → leave it alone and warn, naming both
///    numbers and nothing else. The file was written by a newer binary; stamping
///    the version back down would tell that binary its own migration had already
///    run, and [`RegisteredProject::extra`] is what keeps its data intact in the
///    meantime.
/// 3. Equal → nothing happens, which is what makes this **idempotent by
///    construction**. `the_migration_is_idempotent` asserts it.
fn migrate(config: &mut Config) {
    if config.version < CONFIG_SCHEMA_VERSION {
        config.version = CONFIG_SCHEMA_VERSION;
    } else if config.version > CONFIG_SCHEMA_VERSION {
        tracing::warn!(
            recorded = config.version,
            supported = CONFIG_SCHEMA_VERSION,
            "the config records a newer schema version than this build supports",
        );
    }
}

/// Load config from the given path. Returns a new default Config if the file doesn't exist.
pub fn load_config(path: &Path) -> anyhow::Result<Config> {
    if !path.exists() {
        return Ok(Config::new());
    }
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read config: {}", path.display()))?;
    let mut config: Config = serde_json::from_str(&content)
        .with_context(|| format!("Failed to parse config JSON: {}", path.display()))?;
    migrate(&mut config);
    Ok(config)
}

/// Save config atomically using tempfile + rename.
///
/// A symlinked config stays a link: the file it points to is replaced, and the
/// temp file sits beside that file, so the rename stays on one filesystem. A link
/// whose target does not exist has nothing to keep and is replaced by a file.
pub fn save_config(config: &Config, path: &Path) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("Failed to create config directory: {}", parent.display()))?;
    }

    let target = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let dir = target.parent().unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(dir).context("Failed to create temp file for config")?;
    let json = serde_json::to_string_pretty(config).context("Failed to serialize config")?;
    tmp.write_all(json.as_bytes())
        .context("Failed to write config to temp file")?;
    tmp.persist(&target)
        .with_context(|| format!("Failed to persist config to {}", path.display()))?;

    Ok(())
}

/// Read `config.json`, run `mutate` on what was read, and write it back only if
/// the mutation changed something.
///
/// Why it exists: a long-lived process (the TUI) holds a copy of the registry
/// loaded at startup, and writing that whole copy back undid whatever another
/// process (`gsd-meta-manager add`/`remove`, a second TUI, the user's editor) had
/// done in the meantime (quick 261125-kfc). Every registry writer in a long-lived
/// process must go through here instead: it re-reads the file, re-runs only the
/// caller's own registry operation on what it read, so the registry's own refusals
/// (duplicate alias, unknown alias, linked worktree) judge the registry as it is
/// now, and no entry is ever rewritten from a stale copy.
///
/// Return shape:
/// - Outer `Err`: the file could not be read or parsed, the result could not be
///   serialized, or the write failed. Nothing was written, and `mutate` did not
///   run when the read failed. A file that does not parse is never overwritten.
/// - Inner `Err`: `mutate` refused. Nothing was written, and the returned config
///   is the one as loaded, with none of the refused mutation applied.
/// - Otherwise the config as it now is on disk. A mutation that changes nothing
///   touches no file and creates no directory.
///
/// A missing file reads as an empty registry, so the first write ever works.
/// The write is [`save_config`]'s atomic tempfile + rename.
///
/// Residual race [inferred]: there is no cross-process lock, so two writes that
/// land within the same few milliseconds (between this read and the rename) can
/// still lose one of them. Every writer is user-paced, so this is accepted and
/// documented in `docs/CONFIGURATION.md`.
pub fn update_config<T, E>(
    path: &Path,
    mutate: impl FnOnce(&mut Config) -> Result<T, E>,
) -> anyhow::Result<(Config, Result<T, E>)> {
    let loaded = load_config(path)?;
    let mut config = loaded.clone();
    let outcome = mutate(&mut config);
    if outcome.is_err() {
        return Ok((loaded, outcome));
    }
    let before = serde_json::to_value(&loaded).context("Failed to serialize config")?;
    let after = serde_json::to_value(&config).context("Failed to serialize config")?;
    if before != after {
        save_config(&config, path)?;
    }
    Ok((config, outcome))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real pre-Phase-17 `config.json`, byte for byte.
    ///
    /// **Deliberately a literal, never a serialised `Config`.** Serialising a
    /// `Config` and reading it back tests the round-trip; only a literal written
    /// the way the old binary wrote it tests the *migration*, which is the thing
    /// that decides whether a user who upgrades wakes up with an opted-in
    /// project (D-15).
    const PRE_PHASE_17_CONFIG: &str = r#"{
  "version": 1,
  "projects": {
    "alpha": {
      "path": "/home/testuser/projects/alpha",
      "added": "2026-01-04T09:15:00+00:00"
    },
    "beta": {
      "path": "/home/testuser/projects/beta",
      "added": "2026-02-17T22:41:03+00:00"
    }
  },
  "preferences": {
    "hooks": {
      "pre_create": null,
      "post_create": null
    },
    "gsd_integration": true
  }
}"#;

    /// A config written by a binary from this build's future.
    ///
    /// An invented key on every level this build models (the top level, a registry
    /// entry, the preferences, a third hook) plus a schema version well above
    /// [`CONFIG_SCHEMA_VERSION`].
    const FUTURE_CONFIG: &str = r#"{
  "version": 99,
  "projects": {
    "gamma": {
      "path": "/home/testuser/projects/gamma",
      "added": "2027-03-01T00:00:00+00:00",
      "driver_quarantine_until": "2027-04-01T00:00:00+00:00"
    }
  },
  "preferences": {
    "hooks": {
      "pre_create": null,
      "post_create": null,
      "pre_remove": "echo bye"
    },
    "gsd_integration": false,
    "driver_nice_level": 7
  },
  "fleet": {
    "groups": ["home", "work"]
  }
}"#;

    /// A real pre-Phase-21 `config.json`, byte for byte: an opt-in carrying the
    /// legacy `claude_md_digest` with the `fnv1a64:` prefix that version wrote, and
    /// **no** `prompt_inputs` key at all.
    ///
    /// **A byte literal, never a serialised `Config`.** The same distinction
    /// [`PRE_PHASE_17_CONFIG`] and [`PRE_PHASE_19_CONFIG`] record: round-tripping
    /// a struct would pass even if `prompt_inputs` had been made mandatory, and
    /// mandatory is exactly the failure that would force a migration of a
    /// user-owned file.
    const PRE_PHASE_21_CONFIG: &str = r#"{
  "version": 2,
  "projects": {
    "alpha": {
      "path": "/home/testuser/projects/alpha",
      "added": "2026-01-04T09:15:00+00:00",
      "driver_opt_in": {
        "opted_in_at": "2026-07-29T11:59:00Z",
        "claude_md_digest": "fnv1a64:0123456789abcdef"
      }
    }
  },
  "preferences": {
    "hooks": {
      "pre_create": null,
      "post_create": null
    },
    "gsd_integration": false
  }
}"#;

    /// A config written by a binary from this build's future, carrying an
    /// unknown key **nested inside `driver_opt_in`**.
    ///
    /// Distinct from [`FUTURE_CONFIG`], whose invented keys sit one level up. The
    /// nesting is the whole point: until Phase 21 `DriverOptIn` carried no
    /// `extra` flatten, so a key at *this* depth was silently deleted by a
    /// load-and-save while a key at the entry level survived.
    const FUTURE_CONFIG_NESTED_UNKNOWN: &str = r#"{
  "version": 2,
  "projects": {
    "alpha": {
      "path": "/home/testuser/projects/alpha",
      "added": "2026-01-04T09:15:00+00:00",
      "driver_opt_in": {
        "opted_in_at": "2026-07-29T11:59:00Z",
        "claude_md_digest": null,
        "prompt_inputs": [],
        "driver_attestation_v3": "a key this build has never heard of"
      }
    }
  },
  "preferences": {}
}"#;

    /// A real pre-Phase-19 `config.json`, byte for byte: schema version 2, one
    /// opted-in project, and a `driver_opt_in` record carrying exactly the two
    /// fields Phase 17 wrote.
    ///
    /// **Deliberately a literal, never a serialised `Config`** — the same
    /// distinction [`PRE_PHASE_17_CONFIG`] records. Serialising a `Config` and
    /// reading it back tests the round-trip, which would pass even if every new
    /// field had been made mandatory; only a literal written the way the old
    /// binary wrote it tests the *migration*, which is what decides whether a
    /// user who upgrades wakes up inside a namespace or a cap they never chose.
    const PRE_PHASE_19_CONFIG: &str = r#"{
  "version": 2,
  "projects": {
    "alpha": {
      "path": "/home/testuser/projects/alpha",
      "added": "2026-01-04T09:15:00+00:00",
      "driver_opt_in": {
        "opted_in_at": "2026-07-29T11:59:00Z",
        "claude_md_digest": "fnv1a:0123456789abcdef"
      }
    }
  },
  "preferences": {
    "hooks": {
      "pre_create": null,
      "post_create": null
    },
    "gsd_integration": true,
    "driver_max_concurrent": 1
  }
}"#;

    fn write_config(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("config.json");
        std::fs::write(&path, body).expect("the fixture config is writable");
        path
    }

    fn read_json(path: &Path) -> Value {
        let text = std::fs::read_to_string(path).expect("the saved config is readable");
        serde_json::from_str(&text).expect("the saved config is JSON")
    }

    /// Register `/p/<alias>` the way every writer does: through [`update_config`].
    fn add_project(path: &Path, alias: &str) {
        let (_, outcome) = update_config(path, |config| {
            config
                .projects
                .insert(alias.to_owned(), entry(&format!("/p/{alias}"), "now"));
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("the config is updated");
        outcome.expect("the project is added");
    }

    #[test]
    fn a_pre_phase_17_config_loads_with_every_project_not_opted_in() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(dir.path(), PRE_PHASE_17_CONFIG);

        let config = load_config(&path).expect("a version 1 config must still parse");

        assert_eq!(
            config.version, CONFIG_SCHEMA_VERSION,
            "the read-side migration lifts the recorded version in memory"
        );
        assert_eq!(config.projects.len(), 2, "both projects survive the load");

        // The load-bearing assertion of this entire plan.
        for (alias, entry) in &config.projects {
            assert!(
                entry.driver_opt_in.is_none(),
                "reading an old config must never enrol a project into being \
                 driven, but '{alias}' came back opted in (D-15, FEATURES:236)"
            );
        }

        assert_eq!(
            config.preferences.driver_max_concurrent, 1,
            "a preferences object with no such key defaults to one, not zero"
        );
        assert!(
            config.preferences.gsd_integration,
            "the pre-existing preference is carried through unchanged"
        );

        let alpha = &config.projects["alpha"];
        assert_eq!(alpha.path, PathBuf::from("/home/testuser/projects/alpha"));
        assert_eq!(alpha.added, "2026-01-04T09:15:00+00:00");
        let beta = &config.projects["beta"];
        assert_eq!(beta.path, PathBuf::from("/home/testuser/projects/beta"));
        assert_eq!(beta.added, "2026-02-17T22:41:03+00:00");
    }

    #[test]
    fn a_pre_phase_19_config_loads_with_every_envelope_field_absent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(dir.path(), PRE_PHASE_19_CONFIG);

        let config = load_config(&path).expect("a version 2 config must still parse");

        assert_eq!(
            config.version, CONFIG_SCHEMA_VERSION,
            "adding `#[serde(default)]` fields is not a schema change; version 2 still means \
             exactly the one thing its doc says it means"
        );

        let opt_in = config.projects["alpha"]
            .driver_opt_in
            .as_ref()
            .expect("the recorded opt-in survives the load unchanged");
        assert_eq!(opt_in.opted_in_at, "2026-07-29T11:59:00Z");
        assert_eq!(
            opt_in.claude_md_digest.as_deref(),
            Some("fnv1a:0123456789abcdef")
        );

        // The load-bearing assertion: reading an old config must never
        // silently enrol a project into a namespace or a cap it did not choose.
        assert!(
            opt_in.branch_namespace.is_none(),
            "an old config must not acquire a push namespace by being read — the envelope's \
             own default applies, resolved in one place (D-30)"
        );
        assert!(
            opt_in.credential.is_none(),
            "an old config must not acquire a credential source by being read; no credential \
             is the default, and it fails closed rather than reaching for the user's own \
             (SAFE-05, D-18)"
        );
        assert!(
            opt_in.pr_cap_per_24h.is_none(),
            "an old config must not acquire a PR cap by being read"
        );
        assert!(opt_in.pr_cap_per_run.is_none());
    }

    #[test]
    fn a_credential_source_round_trips_through_self_describing_json() {
        let env: CredentialSource =
            serde_json::from_str(r#"{"source":"env","var":"GSD_MM_GIT_TOKEN"}"#)
                .expect("the env form parses");
        assert_eq!(
            env,
            CredentialSource::Env {
                var: "GSD_MM_GIT_TOKEN".to_string()
            }
        );

        let command: CredentialSource =
            serde_json::from_str(r#"{"source":"command","argv":["gh","auth","token"]}"#)
                .expect("the command form parses");
        assert_eq!(
            command,
            CredentialSource::Command {
                argv: vec!["gh".to_string(), "auth".to_string(), "token".to_string()],
            },
            "the command is argv, never a shell string — a shell in this path would make a \
             credential lookup into an arbitrary-command seam"
        );

        let rendered = serde_json::to_string(&command).expect("serialises");
        assert!(
            rendered.contains(r#""source":"command""#),
            "the tag is what makes the registry file readable without a schema, got {rendered}"
        );
    }

    /// T-19-73 / D-18: `CredentialSource` has exactly two variants, and the
    /// absent third one ("a literal token in the registry file") is the
    /// decision, not an omission. Two layers pin it. The exhaustive `match`
    /// below is the compile-time pin against ANY new variant (E0004 in the
    /// test build). The serde probes are the runtime pin against a
    /// literal-token shape. They check for `unknown variant` and not a bare
    /// `is_err()`, because a new variant whose field is named differently
    /// would reject a probe with a missing-field error and still pass that.
    #[test]
    fn a_credential_source_has_no_literal_token_variant() {
        fn tag(source: &CredentialSource) -> &'static str {
            // Adding a variant here is a security decision (SAFE-05, D-18),
            // not a mechanical arm.
            match source {
                CredentialSource::Env { .. } => "env",
                CredentialSource::Command { .. } => "command",
            }
        }

        let values = [
            CredentialSource::Env {
                var: "GSD_MM_GIT_TOKEN".to_string(),
            },
            CredentialSource::Command {
                argv: vec!["gh".to_string(), "auth".to_string(), "token".to_string()],
            },
        ];
        let mut tags = Vec::new();
        for value in &values {
            let json = serde_json::to_value(value).expect("serialises");
            assert_eq!(
                json["source"],
                tag(value),
                "the witness tag drifted from serde's tag for {value:?}"
            );
            tags.push(tag(value));
        }
        assert_eq!(tags, ["env", "command"]);

        for probe in [
            r#"{"source":"literal","token":"x"}"#,
            r#"{"source":"token","token":"x"}"#,
            r#"{"source":"plaintext","value":"x"}"#,
        ] {
            let err = serde_json::from_str::<CredentialSource>(probe)
                .expect_err(&format!("a literal-token shape parsed: {probe}"));
            assert!(
                err.to_string().contains("unknown variant"),
                "probe {probe} must be rejected as an unknown variant, got: {err}"
            );
        }
    }

    #[test]
    fn the_migration_is_idempotent() {
        let mut config: Config =
            serde_json::from_str(PRE_PHASE_17_CONFIG).expect("the fixture parses");

        migrate(&mut config);
        let once = serde_json::to_string_pretty(&config).expect("serialises");
        migrate(&mut config);
        let twice = serde_json::to_string_pretty(&config).expect("serialises");

        assert_eq!(
            once, twice,
            "running the migration on an already-migrated config must change nothing"
        );
        assert_eq!(config.version, CONFIG_SCHEMA_VERSION);
    }

    fn egress_project(driver: serde_json::Value) -> RegisteredProject {
        let mut extra = Map::new();
        if !driver.is_null() {
            extra.insert(DRIVER_KEY.to_owned(), driver);
        }
        RegisteredProject {
            path: PathBuf::from("/p"),
            added: "now".to_owned(),
            driver_opt_in: None,
            extra,
        }
    }

    fn allow(driver: serde_json::Value) -> Result<Vec<String>, EgressConfigError> {
        egress_project(driver).driver_egress_allowlist()
    }

    #[test]
    fn the_egress_of_an_alias_names_the_place_of_a_mistake() {
        let mut config = Config::new();
        for (alias, driver) in [
            (
                "good",
                serde_json::json!({"egress": {"hosts": ["example.org"]}}),
            ),
            ("bad", serde_json::json!({"egress": []})),
        ] {
            let project = egress_project(driver);
            config.projects.insert(alias.to_owned(), project);
        }
        let good = vec!["example.org".to_owned()];
        assert_eq!(config.egress_allowlist_for("good"), Ok(good));
        assert_eq!(config.egress_allowlist_for("unknown"), Ok(Vec::new()));
        let reason = config.projects["bad"]
            .driver_egress_allowlist()
            .unwrap_err();
        assert_eq!(
            config.egress_allowlist_for("bad"),
            Err(format!("projects.bad.{reason}"))
        );
    }

    #[test]
    fn no_egress_key_means_no_egress_at_all() {
        assert_eq!(allow(serde_json::Value::Null), Ok(vec![]));
        assert_eq!(allow(serde_json::json!({})), Ok(vec![]));
        assert_eq!(allow(serde_json::json!({"egress": {}})), Ok(vec![]));
        assert_eq!(
            allow(serde_json::json!({"egress": {"presets": [], "hosts": []}})),
            Ok(vec![])
        );
    }

    #[test]
    fn presets_then_hosts_expand_lowercased_with_the_first_occurrence_kept() {
        let got = allow(serde_json::json!({"egress": {
            "presets": ["rust", "github-read"],
            "hosts": ["Example.ORG", "crates.io"]
        }}))
        .unwrap();
        assert_eq!(
            got,
            [
                "index.crates.io",
                "static.crates.io",
                "crates.io",
                "github.com",
                "codeload.github.com",
                "objects.githubusercontent.com",
                "example.org"
            ]
        );
        assert_eq!(
            allow(serde_json::json!({"egress": {"presets": ["npm"]}})),
            Ok(vec!["registry.npmjs.org".to_owned()])
        );
        assert_eq!(
            allow(serde_json::json!({"egress": {"presets": ["python"]}})),
            Ok(vec![
                "pypi.org".to_owned(),
                "files.pythonhosted.org".to_owned()
            ])
        );
    }

    #[test]
    fn an_unknown_preset_or_a_non_string_entry_is_refused_naming_it() {
        let err = allow(serde_json::json!({"egress": {"presets": ["rsut"]}})).unwrap_err();
        assert!(err.detail.contains("rsut"), "{err}");
        assert!(allow(serde_json::json!({"egress": {"hosts": [7]}})).is_err());
        assert!(allow(serde_json::json!({"egress": {"presets": [null]}})).is_err());
        assert!(allow(serde_json::json!({"egress": {"hosts": "x.org"}})).is_err());
        assert!(allow(serde_json::json!({"egress": "rust"})).is_err());
        assert!(allow(serde_json::json!("egress")).is_err());
    }

    #[test]
    fn a_host_that_is_not_a_plain_dns_name_is_refused_naming_it() {
        for bad in [
            "https://x.org",
            "x.org:443",
            "x.org/p",
            "*.x.org",
            "1.2.3.4",
            "[::1]",
            "localhost",
            "api.anthropic.com",
            "API.Anthropic.com",
            "",
            "x..org",
            "x.org.",
            "-x.org",
            "x-.org",
            "x_y.org",
            "x.org\n",
        ] {
            let err = allow(serde_json::json!({"egress": {"hosts": [bad]}})).unwrap_err();
            assert!(err.detail.contains(&format!("{bad:?}")), "{bad:?}: {err}");
        }
        let long = format!("{}.org", "a".repeat(250));
        assert!(allow(serde_json::json!({"egress": {"hosts": [long]}})).is_err());
        let err =
            allow(serde_json::json!({"egress": {"hosts": ["api.anthropic.com"]}})).unwrap_err();
        assert!(err.detail.contains("inference proxy"), "{err}");
    }

    #[test]
    fn the_presets_are_exactly_the_context_lists_and_never_the_inference_host() {
        let names: Vec<&str> = EGRESS_PRESETS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["rust", "github-read", "npm", "python"]);
        for (_, hosts) in EGRESS_PRESETS {
            assert!(!hosts.contains(&INFERENCE_HOST));
            for host in *hosts {
                assert_eq!(validate_egress_host(host).as_deref(), Ok(*host));
            }
        }
    }

    #[test]
    fn an_egress_key_round_trips_through_load_and_save_untouched() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(
            dir.path(),
            r#"{"version":2,"projects":{"a":{"path":"/p","added":"x","driver":{"egress":{"presets":["rust"],"hosts":["example.org"]}}}}}"#,
        );
        let config = load_config(&path).expect("loads");
        assert_eq!(
            config.projects["a"].driver_egress_allowlist().unwrap(),
            [
                "index.crates.io",
                "static.crates.io",
                "crates.io",
                "example.org"
            ]
        );
        save_config(&config, &path).expect("saves");
        let reloaded = load_config(&path).expect("reloads");
        assert_eq!(
            reloaded.projects["a"].extra["driver"],
            serde_json::json!({"egress":{"presets":["rust"],"hosts":["example.org"]}})
        );
    }

    #[test]
    fn a_config_written_by_a_newer_binary_keeps_its_unknown_fields_and_its_version() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(dir.path(), FUTURE_CONFIG);

        let config = load_config(&path).expect("a future config must still parse");

        assert_eq!(
            config.version, 99,
            "a higher recorded version is never downgraded — doing so would tell \
             the newer binary its own migration had already run"
        );

        add_project(&path, "delta");
        let saved = read_json(&path);

        assert_eq!(saved["version"], 99, "the recorded version is kept");
        assert_eq!(saved["projects"]["delta"]["path"], "/p/delta");
        assert_eq!(
            saved["projects"]["gamma"]["driver_quarantine_until"], "2027-04-01T00:00:00+00:00",
            "an unknown key of a registry entry must survive a save"
        );
        assert_eq!(
            saved["preferences"]["driver_nice_level"], 7,
            "an unknown preference must survive a save"
        );
        assert_eq!(
            saved["fleet"],
            serde_json::json!({"groups": ["home", "work"]}),
            "an unknown top-level key must survive a save"
        );
        assert_eq!(
            saved["preferences"]["hooks"]["pre_remove"], "echo bye",
            "an unknown hook must survive a save"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_stays_a_link_and_its_target_is_updated() {
        use std::os::unix::fs::symlink;

        fn names(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .expect("the folder is readable")
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        let dir = tempfile::tempdir().expect("temp dir");
        let (real, linked) = (dir.path().join("real"), dir.path().join("linked"));
        std::fs::create_dir(&real).unwrap();
        std::fs::create_dir(&linked).unwrap();
        let target = write_config(&real, r#"{"version":2,"projects":{}}"#);
        let link = linked.join("config.json");
        symlink("../real/config.json", &link).unwrap();
        let link_to_link = linked.join("second.json");
        symlink("config.json", &link_to_link).unwrap();

        for (path, alias) in [(&link, "a"), (&link_to_link, "b")] {
            add_project(path, alias);
            for path in [&link, &link_to_link] {
                assert!(
                    std::fs::symlink_metadata(path).unwrap().is_symlink(),
                    "{} must stay a link after adding {alias}",
                    path.display()
                );
            }
            assert_eq!(
                read_json(&target)["projects"][alias]["path"],
                format!("/p/{alias}")
            );
        }
        assert_eq!(names(&real), ["config.json"]);
        assert_eq!(names(&linked), ["config.json", "second.json"]);
    }

    #[test]
    fn a_pre_phase_21_opt_in_loads_with_no_migration_and_reads_as_re_confirm() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(dir.path(), PRE_PHASE_21_CONFIG);

        let config = load_config(&path).expect(
            "a config written before `prompt_inputs` existed must load unchanged; \
             needing a migration here is the one-way door the record shape exists to avoid",
        );
        let opt_in = config.projects["alpha"]
            .driver_opt_in
            .as_ref()
            .expect("the opt-in record survives");

        assert_eq!(
            opt_in.claude_md_digest.as_deref(),
            Some("fnv1a64:0123456789abcdef"),
            "the legacy key is kept, not dropped — that is what makes an older \
             binary's load-and-save non-destructive"
        );
        assert!(
            opt_in.prompt_inputs.is_empty(),
            "an absent `prompt_inputs` key defaults to empty rather than failing to parse"
        );

        // The safe reading: a record that never disclosed anything cannot stand
        // as an informed approval of what reaches a prompt.
        let drift = crate::registry::check_prompt_input_drift(dir.path(), opt_in);
        assert_eq!(
            drift,
            Some(crate::registry::OptInDrift::NothingDisclosed),
            "a pre-disclosure opt-in must re-confirm, never silently pass the gate"
        );
    }

    #[test]
    fn an_unknown_key_nested_inside_the_opt_in_survives_a_load_and_save() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(dir.path(), FUTURE_CONFIG_NESTED_UNKNOWN);

        let config = load_config(&path).expect("a future config must still parse");
        save_config(&config, &path).expect("the round-tripped config saves");
        let text = std::fs::read_to_string(&path).expect("the saved config is readable");

        assert!(
            text.contains("driver_attestation_v3"),
            "an unknown key INSIDE `driver_opt_in` must survive a save by this \
             build. Before Phase 21 added the `extra` flatten to `DriverOptIn` \
             this failed, while the same assertion one level up passed — which is \
             why T-21-20's 'the existing flatten-preservation posture' was a paper \
             mitigation at this nesting level. Got:\n{text}"
        );
    }

    #[test]
    fn a_digest_from_an_unknown_hash_family_reads_as_re_confirm() {
        let dir = tempfile::tempdir().expect("temp dir");

        // Matched on "is not sha256:", NOT on "is fnv1a64:". The pre-Phase-19
        // fixture in this very file carries `fnv1a:` — a real legacy value an
        // exact-prefix match would sail straight past.
        for legacy in [
            "fnv1a64:0123456789abcdef",
            "fnv1a:0123456789abcdef",
            "blake3:00112233",
            "0123456789abcdef",
        ] {
            let opt_in = DriverOptIn {
                opted_in_at: "2026-07-29T11:59:00Z".to_string(),
                claude_md_digest: None,
                prompt_inputs: vec![PromptInput {
                    path: "CLAUDE.md".to_string(),
                    digest: Some(legacy.to_string()),
                    extra: Default::default(),
                }],
                extra: Default::default(),
                branch_namespace: None,
                credential: None,
                pr_cap_per_24h: None,
                pr_cap_per_run: None,
            };

            let drift = crate::registry::check_prompt_input_drift(dir.path(), &opt_in);
            assert!(
                matches!(
                    drift,
                    Some(crate::registry::OptInDrift::LegacyDigest { .. })
                ),
                "`{legacy}` names a hash family this binary does not compute, so it \
                 must re-confirm rather than read as a match or as an error. Got: {drift:?}"
            );
        }
    }

    #[test]
    fn driver_max_concurrent_defaults_to_one_from_default_and_from_empty_json() {
        // Two arms because there are two independent ways to reach a zero, and
        // each arm catches exactly one of them. This one fails if `Default` is
        // derived: `usize::default()` is 0.
        assert_eq!(
            Preferences::default().driver_max_concurrent,
            1,
            "a derived `Default` would make this 0, which means 'no run may ever \
             start' (D-18)"
        );
        // And this one fails if the serde attribute is a bare
        // `#[serde(default)]` rather than the named function — the half that only
        // shows up when a real config predating the field is loaded.
        assert_eq!(
            serde_json::from_str::<Preferences>("{}")
                .expect("an empty preferences object parses")
                .driver_max_concurrent,
            1,
            "an absent key must default to one via `default_driver_max_concurrent`"
        );
    }

    /// quick-260926-dyf D-06 / I-1: mouse capture defaults ON from both `Default`
    /// and an absent key, an explicit `false` is honoured, and it survives a
    /// save/load round trip.
    #[test]
    fn mouse_preference_defaults_to_true_from_default_and_from_empty_json() {
        assert!(Preferences::default().mouse);
        let empty: Config = serde_json::from_str(r#"{"version":1,"projects":{},"preferences":{}}"#)
            .expect("parses");
        assert!(empty.preferences.mouse, "an absent key defaults to true");
        let off: Config =
            serde_json::from_str(r#"{"version":1,"projects":{},"preferences":{"mouse":false}}"#)
                .expect("parses");
        assert!(!off.preferences.mouse);

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.json");
        save_config(&off, &path).expect("save");
        assert!(!load_config(&path).expect("load").preferences.mouse);
        // A missing file is the default config, mouse on.
        assert!(
            load_config(&dir.path().join("absent.json"))
                .expect("load")
                .preferences
                .mouse
        );
    }

    // -- preferences.driver.open_pr (28-08, D-26)

    fn prefs(json: &str) -> Preferences {
        serde_json::from_str(json).expect("preferences parse")
    }

    #[test]
    fn open_pr_is_off_unless_the_user_turned_it_on() {
        assert!(!Preferences::default().driver_open_pr(), "absent");
        assert!(!prefs("{}").driver_open_pr(), "empty preferences");
        assert!(!prefs(r#"{"driver": {}}"#).driver_open_pr(), "no key");
        assert!(prefs(r#"{"driver": {"open_pr": true}}"#).driver_open_pr());
        assert!(!prefs(r#"{"driver": {"open_pr": false}}"#).driver_open_pr());
    }

    #[test]
    fn open_pr_reads_only_a_real_boolean() {
        for odd in [
            r#"{"driver": {"open_pr": "true"}}"#,
            r#"{"driver": {"open_pr": 1}}"#,
            r#"{"driver": {"open_pr": null}}"#,
            r#"{"driver": "open_pr"}"#,
            r#"{"driver": [true]}"#,
            r#"{"open_pr": true}"#,
        ] {
            assert!(!prefs(odd).driver_open_pr(), "{odd}");
        }
    }

    #[test]
    fn the_open_pr_key_survives_a_round_trip() {
        let before = prefs(r#"{"driver": {"open_pr": true, "other": 7}}"#);
        let text = serde_json::to_string(&before).expect("serialize");
        let after: Preferences = serde_json::from_str(&text).expect("parse");
        assert!(after.driver_open_pr());
        assert_eq!(after.extra["driver"]["other"], 7);
    }

    #[test]
    fn owner_stale_days_defaults_to_thirty_and_clamps() {
        assert_eq!(Preferences::default().owner_stale_days(), 30, "absent");
        assert_eq!(
            prefs(r#"{"owner": {"stale_days": 45}}"#).owner_stale_days(),
            45
        );
        assert_eq!(
            prefs(r#"{"owner": {"stale_days": 0}}"#).owner_stale_days(),
            1
        );
        assert_eq!(
            prefs(r#"{"owner": {"stale_days": 99999}}"#).owner_stale_days(),
            3650
        );
        assert_eq!(
            prefs(r#"{"owner": {"stale_days": "45"}}"#).owner_stale_days(),
            30,
            "a string is not a number"
        );
        assert_eq!(prefs(r#"{"owner": "x"}"#).owner_stale_days(), 30);
    }

    #[test]
    fn owner_fold_days_defaults_to_ninety_and_clamps() {
        assert_eq!(Preferences::default().owner_fold_days(), 90, "absent");
        assert_eq!(
            prefs(r#"{"owner": {"fold_days": 45}}"#).owner_fold_days(),
            45
        );
        assert_eq!(prefs(r#"{"owner": {"fold_days": 0}}"#).owner_fold_days(), 1);
        assert_eq!(
            prefs(r#"{"owner": {"fold_days": 99999}}"#).owner_fold_days(),
            3650
        );
        assert_eq!(
            prefs(r#"{"owner": {"fold_days": "45"}}"#).owner_fold_days(),
            90,
            "a string is not a number"
        );
        assert_eq!(prefs(r#"{"owner": "x"}"#).owner_fold_days(), 90);
    }

    // ----- update_config (quick 261125-kfc) -----

    fn entry(path: &str, added: &str) -> RegisteredProject {
        RegisteredProject {
            path: PathBuf::from(path),
            added: added.to_owned(),
            driver_opt_in: None,
            extra: Map::new(),
        }
    }

    fn config_with(entries: &[(&str, &str)]) -> Config {
        let mut config = Config::new();
        for (alias, added) in entries {
            config
                .projects
                .insert((*alias).to_owned(), entry(&format!("/p/{alias}"), added));
        }
        config
    }

    fn keys(config: &Config) -> Vec<String> {
        let mut keys: Vec<String> = config.projects.keys().cloned().collect();
        keys.sort();
        keys
    }

    #[test]
    fn an_update_applies_to_the_file_on_disk_not_to_a_stale_copy() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.json");
        save_config(
            &config_with(&[("a", "2026-01-01"), ("b", "2026-01-01")]),
            &path,
        )
        .expect("seed");

        // Another writer removes `a` and adds `c`.
        let mut other = load_config(&path).expect("load");
        other.projects.remove("a");
        other
            .projects
            .insert("c".to_owned(), entry("/p/c", "2026-02-02"));
        save_config(&other, &path).expect("other writer");

        let (fresh, outcome) = update_config(&path, |config| {
            config
                .projects
                .insert("d".to_owned(), entry("/p/d", "2026-03-03"));
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("update");
        assert!(outcome.is_ok());

        let on_disk = load_config(&path).expect("reload");
        assert_eq!(keys(&on_disk), ["b", "c", "d"]);
        assert_eq!(on_disk.projects["c"].added, "2026-02-02");
        assert!(!on_disk.projects.contains_key("a"));
        assert_eq!(keys(&fresh), keys(&on_disk));
    }

    #[test]
    fn a_refused_mutation_writes_nothing_and_returns_the_config_as_loaded() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.json");
        save_config(&config_with(&[("a", "2026-01-01")]), &path).expect("seed");
        let before = std::fs::read(&path).expect("read");

        let (fresh, outcome) = update_config(&path, |config| {
            config
                .projects
                .insert("x".to_owned(), entry("/p/x", "2026-01-01"));
            Err::<(), _>("refused")
        })
        .expect("a refusal is not an outer error");

        assert_eq!(outcome, Err("refused"));
        assert!(!fresh.projects.contains_key("x"));
        assert_eq!(std::fs::read(&path).expect("read"), before);
    }

    #[test]
    fn a_mutation_that_changes_nothing_leaves_the_file_untouched() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.json");
        // Compact JSON, not save_config's pretty form: any rewrite would show.
        let compact = r#"{"version":2,"projects":{"a":{"path":"/p/a","added":"2026-01-01"}}}"#;
        std::fs::write(&path, compact).expect("seed");

        let (_, outcome) =
            update_config(&path, |_| Ok::<_, std::convert::Infallible>(())).expect("update");
        assert!(outcome.is_ok());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), compact);
    }

    #[test]
    fn an_unreadable_config_fails_before_the_mutation_runs() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.json");
        std::fs::create_dir(&path).expect("a directory where the file belongs");

        let mut ran = false;
        let result = update_config(&path, |_| {
            ran = true;
            Ok::<_, std::convert::Infallible>(())
        });
        assert!(result.is_err());
        assert!(!ran, "the mutation must not run on an unreadable registry");
        assert!(path.is_dir(), "nothing replaced the directory");
    }

    #[test]
    fn an_unparsable_config_is_never_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("config.json");
        std::fs::write(&path, "{ not json").expect("seed");

        let result = update_config(&path, |config| {
            config
                .projects
                .insert("x".to_owned(), entry("/p/x", "2026-01-01"));
            Ok::<_, std::convert::Infallible>(())
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{ not json");
    }

    #[test]
    fn a_missing_config_starts_empty_and_is_written_only_on_a_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sub = dir.path().join("not-yet");
        let path = sub.join("config.json");

        update_config(&path, |_| Ok::<_, std::convert::Infallible>(())).expect("no-op");
        assert!(!sub.exists(), "a no-op creates no directory");

        update_config(&path, |config| {
            config
                .projects
                .insert("a".to_owned(), entry("/p/a", "2026-01-01"));
            Ok::<_, std::convert::Infallible>(())
        })
        .expect("insert");
        assert_eq!(keys(&load_config(&path).expect("load")), ["a"]);
    }
}
