use anyhow::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// Version 2 means only that an entry may carry a [`DriverOptIn`]; version 1 loads unchanged.
/// `Config::version` deliberately has no `#[serde(default)]`: a config without it fails to parse.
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
    /// `None`: the project may only be read. Discovery (`auto_register_from_sessions`) writes
    /// `None` explicitly, so it can never enroll a project into being driven.
    #[serde(default)]
    pub driver_opt_in: Option<DriverOptIn>,
    /// Unmodeled fields, so a save by an older binary never deletes what a newer one wrote. The
    /// legacy `runtime` key ([`RUNTIME_KEY`]) lives here and selects nothing.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The manager-config key naming a project's agent runtime.
pub const RUNTIME_KEY: &str = "runtime";

/// The manager-config preference naming the default agent runtime.
pub const DEFAULT_RUNTIME_KEY: &str = "default_runtime";

impl RegisteredProject {
    /// Presets expanded, then free-form hosts, lowercased and deduplicated. Absent means no CONNECT
    /// egress. An unknown preset or invalid host is an [`EgressConfigError`], never a silent
    /// default.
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

/// Key of a project's driver settings: `projects.<alias>.driver.egress`.
pub const DRIVER_KEY: &str = "driver";

/// The key under [`DRIVER_KEY`] holding the egress allowlist.
const EGRESS_SUBKEY: &str = "egress";

/// The inference host: reached only through the inference proxy, never CONNECT.
const INFERENCE_HOST: &str = "api.anthropic.com";

/// The presets an operator may opt a project into; the default allowlist is empty.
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

/// A lowercased plain DNS name: two or more `a-z0-9-` labels, none starting or ending with `-`, at
/// most 253 characters, last label not all digits (an IP literal), not the inference host.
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

/// The user's deliberate opt-in to driving. A record, not a `bool`, so it cannot be true by
/// accident. Nothing on the launcher path compares its [`DriverOptIn::prompt_inputs`] digests.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct DriverOptIn {
    /// RFC3339 UTC at second precision.
    pub opted_in_at: String,
    /// Legacy FNV-1a fingerprint of `CLAUDE.md`, not a security control: nothing writes or checks
    /// it. Kept so an older binary that re-saves the file still finds it.
    pub claude_md_digest: Option<String>,
    /// The files whose bytes can reach a model prompt, with their digests at opt-in. Absent,
    /// unreadable or changed all mean re-confirm; no gate on the launcher path acts on it.
    #[serde(default)]
    pub prompt_inputs: Vec<PromptInput>,
    /// Needed besides [`RegisteredProject::extra`]: the enclosing struct's flatten does not cover
    /// keys nested in `driver_opt_in`, and a save would delete them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
    /// Legacy, unread, kept to round-trip. Every run pushes to its own branch under
    /// `refs/heads/gsd-auto/<alias>/` (`launcher::push::dest_ref`).
    #[serde(default)]
    pub branch_namespace: Option<String>,
    /// Legacy, unread, kept to round-trip. The launcher pushes from outside the sandbox with the
    /// host's own git credentials (`launcher::push`).
    #[serde(default)]
    pub credential: Option<CredentialSource>,
    /// PRs a driven run may open per rolling 24 hours; `None` is
    /// `envelope::policy::DEFAULT_PR_CAP_PER_24H`. `Option`, so the default is chosen in one place.
    #[serde(default)]
    pub pr_cap_per_24h: Option<u32>,
    /// PRs one driven run may open; `None` is `envelope::policy::DEFAULT_PR_CAP_PER_RUN`.
    #[serde(default)]
    pub pr_cap_per_run: Option<u32>,
}

/// A file whose bytes can reach a model prompt (or [`crate::registry::KEYED_HANDOFF_FAMILY`]) and
/// its digest. Which profile reads it is a fact of the build
/// ([`crate::registry::DISCLOSED_PROMPT_INPUTS`]), so it is not stored.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct PromptInput {
    /// Relative to the project root, so it survives a move or a config sync;
    /// `.planning/HANDOFF.<key>.json` stands for the whole per-session handoff family.
    pub path: String,
    /// `sha256:` digest at opt-in. `None` records that the file did not exist, so its later
    /// appearance is a mismatch.
    pub digest: Option<String>,
    /// As [`DriverOptIn::extra`]: a save must not delete unknown fields.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Legacy value of [`DriverOptIn::credential`]: unread, it confines no push. Deliberately no
/// literal-token variant: `config.json` is not a secret store.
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
        /// argv, never a shell string, so a `;` or flag-shaped value cannot become a second
        /// command.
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

/// An absent key, like a missing file, must still give the mouse-driven TUI.
fn default_mouse() -> bool {
    true
}

/// `Default` is deliberately not derived: that would start the TUI without mouse capture.
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Preferences {
    #[serde(default)]
    pub hooks: HooksConfig,
    #[serde(default)]
    pub gsd_integration: bool,
    /// The startup default; the `M` toggle is never written back. While capture is on, terminal
    /// text selection needs Shift+drag (terminal-dependent).
    #[serde(default = "default_mouse")]
    pub mouse: bool,
    /// As [`RegisteredProject::extra`]. The legacy `default_runtime` ([`DEFAULT_RUNTIME_KEY`]) and
    /// `driver_max_concurrent` keys live here and do nothing.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Preferences {
    /// `preferences.driver.open_pr`: off unless a real JSON `true`, because opening a pull request
    /// is an act the user has to ask for.
    pub fn driver_open_pr(&self) -> bool {
        self.extra
            .get("driver")
            .and_then(|driver| driver.get("open_pr"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

impl Preferences {
    /// `preferences.owner.stale_days` before the inbox marks an item stale: default 30, clamped to
    /// `1..=3650`.
    pub fn owner_stale_days(&self) -> u32 {
        const DEFAULT: u32 = 30;
        self.extra
            .get("owner")
            .and_then(|owner| owner.get("stale_days"))
            .and_then(Value::as_i64)
            .map_or(DEFAULT, |days| days.clamp(1, 3650) as u32)
    }

    /// `preferences.owner.fold_days` before the inbox folds an entry, by its newest part, into
    /// `Stale:` (totals keep it): default 90, clamped to `1..=3650`.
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

    /// An unregistered alias has no egress. The error names the config place and is not escaped for
    /// a terminal.
    pub fn egress_allowlist_for(&self, alias: &str) -> Result<Vec<String>, String> {
        let Some(project) = self.projects.get(alias) else {
            return Ok(Vec::new());
        };
        project
            .driver_egress_allowlist()
            .map_err(|error| format!("projects.{alias}.{error}"))
    }
}

/// In memory only. An older version is stamped current and nothing else changes, so reading never
/// opts a project in. A newer one is left alone: stamping it down would tell that binary its
/// migration had run.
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

/// A missing file is the default config.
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

/// Atomic (tempfile + rename). A symlinked config stays a link: its target is replaced; a dangling
/// link is replaced by a file.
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

/// Re-reads, mutates and writes only on change, so a long-lived process never writes back a stale
/// copy; all its registry writes go through here. An unparsable file is never overwritten.
/// No cross-process lock: writes milliseconds apart can lose one. Outer `Err` is I/O or parse,
/// inner is `mutate` refusing.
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

    /// A literal, never a serialized `Config`: that would test the round-trip, not the migration.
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

    /// Unknown keys on every level and a schema version well above [`CONFIG_SCHEMA_VERSION`].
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

    /// A literal with the legacy `fnv1a64:` digest and no `prompt_inputs`: a serialized struct
    /// would pass even if that field were mandatory.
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

    /// The unknown key is nested inside `driver_opt_in`, where only [`DriverOptIn`]'s own flatten
    /// keeps it.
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

    /// A literal, never a serialized `Config`: reading it must not put the user into a namespace or
    /// cap never chosen.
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

        for (alias, entry) in &config.projects {
            assert!(
                entry.driver_opt_in.is_none(),
                "reading an old config must never enrol a project into being \
                 driven, but '{alias}' came back opted in (D-15, FEATURES:236)"
            );
        }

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

        // Reading an old config must never enroll a project into a namespace or a cap it did not
        // choose.
        assert!(
            opt_in.branch_namespace.is_none(),
            "an old config must not acquire a push namespace by being read — the envelope's \
             own default applies, resolved in one place (D-30)"
        );
        assert!(
            opt_in.credential.is_none(),
            "an old config must not acquire a credential source by being read"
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

    /// `CredentialSource` deliberately has no literal-token variant: the `match` pins new variants,
    /// and the probes check `unknown variant`, since a bare `is_err()` also passes on a missing
    /// field.
    #[test]
    fn a_credential_source_has_no_literal_token_variant() {
        fn tag(source: &CredentialSource) -> &'static str {
            // Adding a variant here is a security decision, not a mechanical arm.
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

    /// A concurrency key of an old config is not modeled: it keeps its value, and a
    /// config without it does not get one.
    #[test]
    fn a_legacy_concurrency_key_is_written_back_as_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = write_config(
            dir.path(),
            r#"{"version":2,"projects":{},"preferences":{"driver_max_concurrent":3}}"#,
        );
        add_project(&path, "a");
        assert_eq!(read_json(&path)["preferences"]["driver_max_concurrent"], 3);

        let path = write_config(dir.path(), r#"{"version":2,"projects":{}}"#);
        add_project(&path, "a");
        let saved = read_json(&path);
        assert_eq!(saved["projects"]["a"]["path"], "/p/a");
        assert!(
            saved["preferences"].get("driver_max_concurrent").is_none(),
            "a save must not add the key: {saved}"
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

        // Match "is not sha256:", not "is fnv1a64:": the legacy `fnv1a:` value would slip past an
        // exact prefix.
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

    /// Mouse capture defaults on from `Default` and an absent key; an explicit `false` survives a
    /// save and load.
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
