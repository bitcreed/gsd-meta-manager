use crate::config::{Config, DriverOptIn, PromptInput, RegisteredProject};
use crate::session_detector::ClaudeSession;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A string judged fit to be a registry key: a private field and one fallible constructor, which
/// only delegates, make an unjudged alias unrepresentable.
/// Invariant: an `Alias` always satisfies [`crate::journal::is_plain_path_component`], so it can
/// name its own envelope root, and it is drawn from [`crate::text::is_identity_char`]'s alphabet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias(String);

/// Why a candidate alias is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AliasRefusal {
    /// Nothing in it can be seen.
    NotVisible,
    /// It carries a character that renders as nothing: on screen it looks like an alias without it.
    InvisibleFormatting {
        /// The candidate, verbatim.
        alias: String,
    },
    Whitespace,
    /// Outside the identity alphabet `[A-Za-z0-9._-]`. A config may already hold such a value, so
    /// the message carries the trade-off and the way out, not only the rule.
    OutsideIdentityAlphabet {
        /// The candidate, verbatim.
        alias: String,
    },
    /// It could not name a directory of its own.
    NotPlainComponent {
        /// The candidate, verbatim.
        alias: String,
    },
}

/// Each variant escapes the candidate through [`crate::text::display_identity`], so no caller has
/// to; `{:?}` only adds the quotes, as what `str`'s `Debug` escapes is up to the standard library.
impl std::fmt::Display for AliasRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Bound once, above the match, so a new variant cannot embed the candidate unescaped.
        let escaped = |alias: &String| crate::text::display_identity(alias);
        match self {
            Self::NotVisible => write!(
                f,
                "an alias must carry a visible name — this one is made entirely \
                 of whitespace, control or zero-width characters, so nothing in \
                 the project list would identify it"
            ),
            Self::InvisibleFormatting { alias } => {
                let alias = escaped(alias);
                write!(
                    f,
                    "the alias {alias:?} carries a character that renders as \
                     nothing, so on screen it is indistinguishable from an alias \
                     that does not. Two aliases that render identically would name \
                     two different projects, two separate driver opt-ins and two \
                     separate envelope roots — and nothing in the interface would \
                     show you which one you were acting on. Choose an alias whose \
                     written form is what you see"
                )
            }
            Self::Whitespace => write!(f, "an alias may not contain whitespace"),
            Self::OutsideIdentityAlphabet { alias } => {
                let alias = escaped(alias);
                write!(
                    f,
                    "the alias {alias:?} uses characters outside A-Z a-z 0-9 . _ - \
                     An alias is how this tool names a project to you and to \
                     itself, so the set it accepts is deliberately small and \
                     finite: outside it, two aliases can render identically while \
                     naming different projects — through a bidi override, a tag \
                     character, a variation selector or a look-alike letter from \
                     another script — and nothing in the interface would show you \
                     which one you were acting on. The project folder itself may be \
                     named anything, in any script; only the alias is restricted. \
                     Register it under an ASCII alias of your choosing. If this \
                     alias is an existing entry an older build accepted, \
                     `remove {alias:?}` still accepts it — remove it and re-add \
                     under an alias from this set"
                )
            }
            Self::NotPlainComponent { alias } => {
                let alias = escaped(alias);
                write!(
                    f,
                    "the alias {alias:?} is not a single plain directory name, so it \
                     could never name its own envelope root; it may not contain a \
                     path separator, `..`, a leading `/`, or an embedded control \
                     character"
                )
            }
        }
    }
}

/// A registry key on its way to removal. It judges nothing, so entries [`Alias`] would refuse can
/// be removed. Like [`crate::text::Untrusted`] it has no `Display`: a raw key cannot be printed by
/// accident.
pub struct LegacyRegistryKey(crate::text::Untrusted);

impl LegacyRegistryKey {
    /// Wrap an argv string, without any judgment.
    pub fn from_argv(raw: String) -> Self {
        Self(crate::text::Untrusted::from_untrusted_source(raw))
    }

    /// The raw bytes, for the lookup and the removal only: `config.projects` is keyed by
    /// exactly these.
    pub fn as_raw_for_lookup_only(&self) -> &str {
        self.0.as_raw_for_logic_only()
    }

    /// The form a human reads, without control or invisible characters.
    pub fn escaped_for_display(&self) -> crate::text::Rendered {
        self.0.shown()
    }

    /// The carrier itself, for [`project_not_found`], which escapes it.
    pub fn as_untrusted(&self) -> &crate::text::Untrusted {
        &self.0
    }
}

/// The ONE producer of the "project not found" sentence. It takes [`crate::text::Untrusted`], not a
/// `&str`, so the escape happens here and only here.
pub fn project_not_found(key: &crate::text::Untrusted) -> anyhow::Error {
    anyhow::anyhow!("Project not found: {}", key.shown())
}

impl Alias {
    /// Judges nothing itself, every clause delegates. The order makes the most specific true
    /// refusal the one the user reads.
    pub fn new(raw: &str) -> Result<Self, AliasRefusal> {
        if !crate::text::carries_visible_content(raw) {
            return Err(AliasRefusal::NotVisible);
        }
        // Invisible formatting is a different question from emptiness: `"demo\u{200b}"` is not
        // blank.
        if crate::text::carries_invisible_formatting(raw) {
            return Err(AliasRefusal::InvisibleFormatting {
                alias: raw.to_string(),
            });
        }
        // A usability rule, stricter than the path-component check below: `"my app"` is a good
        // directory name and a bad alias to type at a shell.
        if raw.contains(char::is_whitespace) {
            return Err(AliasRefusal::Whitespace);
        }
        // Above the path-component check, so a non-ASCII alias gets the message with the trade-off
        // and the way out.
        if !raw.chars().all(crate::text::is_identity_char) {
            return Err(AliasRefusal::OutsideIdentityAlphabet {
                alias: raw.to_string(),
            });
        }
        // Carries the invariant (separators, `..`, control characters): an alias that cannot name
        // an envelope root must not become a registry key.
        if !crate::journal::is_plain_path_component(raw) {
            return Err(AliasRefusal::NotPlainComponent {
                alias: raw.to_string(),
            });
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// Deliberately no `impl Display for Alias`: each interpolation has to choose `as_str()` (lookup,
// path, log) or `crate::text::display_identity` (a human reads it).

/// A linked worktree shares the main repository's history, `.planning/` included, so it would
/// register a project twice; agent worktrees are also deleted later.
/// Typed so the CLI can `downcast_ref` it and name the main worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktreeRefusal {
    /// The path the caller tried to register.
    pub worktree: PathBuf,
    /// The main worktree (or, for a bare repository, the repository itself)
    /// that should be registered instead.
    pub main_worktree: PathBuf,
}

impl std::fmt::Display for LinkedWorktreeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is a git linked worktree, not a project root — register its main worktree instead: {}",
            self.worktree.display(),
            self.main_worktree.display()
        )
    }
}

impl std::error::Error for LinkedWorktreeRefusal {}

/// The structural verdict on a path's git identity.
#[derive(Debug, Clone, PartialEq, Eq)]
enum WorktreeKind {
    /// A main worktree, a submodule, a non-git directory, or a `.git` that is
    /// not a regular file or directory.
    NotLinked,
    /// A linked worktree whose main worktree is the carried path.
    Linked(PathBuf),
    /// A gitfile the structural read could not classify.
    Unknown,
}

/// Cap on a gitfile or `commondir` read (one line each), so a hostile multi-gigabyte file cannot
/// stall the session poll.
const GITFILE_READ_CAP: u64 = 4096;

/// Anything but a regular file is never opened: opening a FIFO blocks until a writer appears, which
/// would freeze the TUI.
fn read_bounded_regular(path: &Path) -> Option<String> {
    use std::io::Read;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(GITFILE_READ_CAP).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Fold `.` and `..` lexically, for a path that may not exist (a pruned admin dir, a deleted
/// worktree).
fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                // `pop` on a root is a no-op, matching how the OS resolves `/..`.
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `<main>/.git` -> `<main>`. A bare repository's common dir is returned as is: it has no main
/// worktree.
fn main_of(common_dir: &Path) -> PathBuf {
    let normalized = common_dir
        .canonicalize()
        .unwrap_or_else(|_| lexical_normalize(common_dir));
    if normalized.file_name().is_some_and(|n| n == ".git") {
        if let Some(parent) = normalized.parent() {
            return parent.to_path_buf();
        }
    }
    normalized
}

fn resolve_against(base: &Path, value: &str) -> PathBuf {
    let p = Path::new(value);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// Filesystem only, no git binary: the first `.git` among the ancestors. A gitfile into a
/// `worktrees/` or `commondir` admin dir is linked, a submodule (`.../modules/...`) is not; a git
/// folder with its own `objects` is a whole repository.
fn classify_worktree(path: &Path) -> WorktreeKind {
    // Absolutize so a relative input never resolves `.git` against the
    // process cwd's ancestors in a surprising way.
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());

    for ancestor in abs.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let dot_git = ancestor.join(".git");
        let Ok(meta) = std::fs::metadata(&dot_git) else {
            continue;
        };
        if meta.is_dir() {
            return WorktreeKind::NotLinked;
        }
        if !meta.is_file() {
            // FIFO, socket, device: git itself rejects a non-regular gitfile, and opening one could
            // block.
            return WorktreeKind::NotLinked;
        }
        let Some(contents) = read_bounded_regular(&dot_git) else {
            return WorktreeKind::Unknown;
        };
        let Some(gitdir) = contents
            .lines()
            .find_map(|l| l.strip_prefix("gitdir:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return WorktreeKind::Unknown;
        };
        // git resolves a relative gitfile against the `.git` file's directory
        // (git 2.48+ can write relative gitdirs via `worktree.useRelativePaths`).
        let g = resolve_against(ancestor, gitdir);

        if let Some(commondir) = read_bounded_regular(&g.join("commondir")) {
            let commondir = commondir.trim();
            if !commondir.is_empty() {
                // Only linked-worktree admin dirs carry `commondir`.
                return WorktreeKind::Linked(main_of(&resolve_against(&g, commondir)));
            }
        }
        if g.join("objects").is_dir() {
            return WorktreeKind::NotLinked;
        }
        let g_norm = lexical_normalize(&g);
        if g_norm
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "worktrees")
        {
            // An admin dir already pruned (or missing `commondir`): the layout
            // `<common>/worktrees/<name>` still names the common dir.
            if let Some(common) = g_norm.parent().and_then(Path::parent) {
                return WorktreeKind::Linked(main_of(common));
            }
        }
        if g_norm.components().any(|c| c.as_os_str() == "modules") {
            return WorktreeKind::NotLinked;
        }
        return WorktreeKind::Unknown;
    }
    WorktreeKind::NotLinked
}

/// Structural first, so the ~5s session poll spawns nothing for ordinary repositories; only an
/// unclassifiable gitfile falls back to [`crate::state_reader::git_ops::git_dir_pair`]. This file
/// has no process-spawn site (`tests/spawn_seam_guard.rs`).
pub fn linked_worktree_main(path: &Path) -> Option<PathBuf> {
    match classify_worktree(path) {
        WorktreeKind::Linked(main) => Some(main),
        WorktreeKind::NotLinked => None,
        WorktreeKind::Unknown => {
            let (git_dir, common_dir) = crate::state_reader::git_ops::git_dir_pair(path)?;
            (git_dir != common_dir).then(|| main_of(&common_dir))
        }
    }
}

fn refuse_linked_worktree(path: &Path) -> Result<()> {
    if let Some(main_worktree) = linked_worktree_main(path) {
        return Err(anyhow::Error::new(LinkedWorktreeRefusal {
            worktree: path.to_path_buf(),
            main_worktree,
        }));
    }
    Ok(())
}

/// The alias whose canonical root is `root`; ties go to the smallest alias, because
/// `projects` is a `HashMap`.
pub fn alias_of_root(config: &Config, root: &Path) -> Option<String> {
    config
        .projects
        .iter()
        .filter(|(_, project)| canon_or_raw(&project.path) == root)
        .map(|(alias, _)| alias.clone())
        .min()
}

/// Refuse a folder that already has an alias: only one of two would be kept up to date.
/// A config that holds two for one folder stays as it is.
pub(crate) fn refuse_registered_folder(config: &Config, path: &Path) -> Result<()> {
    if let Some(alias) = alias_of_root(config, &canon_or_raw(path)) {
        bail!(
            "this project is already registered as '{}'",
            crate::text::render_for_terminal(&alias)
        );
    }
    Ok(())
}

/// The alias must be unique; the path must exist, hold `.planning/`, not be a git linked worktree
/// ([`LinkedWorktreeRefusal`]) and have no other alias, also through a symlink.
pub fn add_project(config: &mut Config, alias: &Alias, path: &Path) -> Result<()> {
    let alias = alias.as_str();

    if config.projects.contains_key(alias) {
        bail!("Alias already exists");
    }

    if !path.exists() {
        bail!("Path does not exist: {}", path.display());
    }

    // Before the `.planning` check: a refusal naming the main worktree is more
    // useful than "No .planning/".
    refuse_linked_worktree(path)?;
    refuse_registered_folder(config, path)?;

    let planning_dir = path.join(".planning");
    if !planning_dir.is_dir() {
        bail!("No .planning/ directory found at: {}", path.display());
    }

    let now = chrono::Utc::now().to_rfc3339();
    config.projects.insert(
        alias.to_string(),
        RegisteredProject {
            path: path.to_path_buf(),
            added: now,
            // Explicit `None`: driving is a separate deliberate act from registering, and
            // `auto_register_from_sessions` reaches this line. No `..Default::default()`, so a new
            // field breaks this line.
            driver_opt_in: None,
            // A fresh entry carries no unknown fields. Also explicit, for the
            // same reason.
            extra: Default::default(),
        },
    );

    Ok(())
}

/// For freshly created projects: only the `.planning/` check is skipped. A git linked worktree
/// ([`LinkedWorktreeRefusal`]) and a folder that has an alias are still refused.
pub fn add_project_unchecked(config: &mut Config, alias: &Alias, path: &Path) -> Result<()> {
    let alias = alias.as_str();

    if config.projects.contains_key(alias) {
        bail!("Alias already exists");
    }

    refuse_linked_worktree(path)?;
    refuse_registered_folder(config, path)?;

    let now = chrono::Utc::now().to_rfc3339();
    config.projects.insert(
        alias.to_string(),
        RegisteredProject {
            path: path.to_path_buf(),
            added: now,
            // See `add_project`: never set by any registration path.
            driver_opt_in: None,
            extra: Default::default(),
        },
    );

    Ok(())
}

/// The only constructor of [`DriverOptIn`] outside tests, so a record in `config.json` proves a
/// deliberate user action. Timestamp format matches a run's `ended_at`.
/// **Does not persist.** The caller calls `save_config`.
pub fn record_opt_in(config: &mut Config, alias: &str) -> Result<()> {
    let Some(entry) = config.projects.get_mut(alias) else {
        // The carrier protects the MESSAGE, not the PARAMETER: a caller that formats `alias` itself
        // is not caught. Every production path except legacy rows has passed `Alias::new`.
        return Err(project_not_found(
            &crate::text::Untrusted::from_untrusted_source(alias.to_string()),
        ));
    };

    let prompt_inputs = current_prompt_inputs(&entry.path);
    entry.driver_opt_in = Some(DriverOptIn {
        opted_in_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        // Deliberately `None`: the legacy key stays on the struct so an older binary that re-saves
        // the config finds it. `prompt_inputs` holds the real digest, `CLAUDE.md` included.
        claude_md_digest: None,
        // Named explicitly, no `..Default::default()`: a new field must break this line.
        prompt_inputs,
        // A fresh record carries no fields this build does not model.
        extra: Default::default(),
        // Explicit `None` (the envelope's defaults, decided in `EnvelopePolicy::resolve`), so a new
        // field breaks this line.
        branch_namespace: None,
        credential: None,
        pr_cap_per_24h: None,
        pr_cap_per_run: None,
    });

    Ok(())
}

/// Disclosure label: which of the two spawns reads a file. Nothing on the launcher path consults
/// the recorded digests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptProfile {
    /// The bounded model seam: an empty tool set and a suppressed `CLAUDE.md`.
    /// Only the enumerated third-party *strings* from these files reach it, and
    /// only inside the labelled untrusted boundary — never the whole file.
    ModelSeam,
    /// The spawn that runs a GSD command; it loads the target repository's `CLAUDE.md` itself.
    Executor,
}

/// One templated entry for every per-session handoff the state reader reads: `<key>` is
/// `<session_id>`, `latest.<role_id>` or `claimed.<role_id>.<session_id>` (gsd-core v1.24.0,
/// ADR-4962). Digest: [`family_digest`].
pub const KEYED_HANDOFF_FAMILY: &str = ".planning/HANDOFF.<key>.json";

/// Every file whose bytes could reach a model prompt; recorded at opt-in, not consulted. An
/// under-broad list misleads the user about what reaches the model.
/// So both `HANDOFF` spellings and the per-session family ([`KEYED_HANDOFF_FAMILY`], one aggregate
/// entry, so a new name is still drift) are listed.
/// Absent files too, with a `None` digest, so their appearance is a mismatch.
pub const DISCLOSED_PROMPT_INPUTS: &[(&str, PromptProfile)] = &[
    ("CLAUDE.md", PromptProfile::Executor),
    (".planning/STATE.md", PromptProfile::ModelSeam),
    (".planning/ROADMAP.md", PromptProfile::ModelSeam),
    (".planning/HANDOFF.json", PromptProfile::ModelSeam),
    (".planning/HANDOFF.md", PromptProfile::ModelSeam),
    (KEYED_HANDOFF_FAMILY, PromptProfile::ModelSeam),
];

/// `None` if absent or unreadable; it is recorded and compared like any value, so a file appearing
/// or vanishing after opt-in is drift.
fn file_digest(project_root: &Path, relative: &str) -> Option<String> {
    let bytes = std::fs::read(project_root.join(relative)).ok()?;
    Some(crate::journal::sha256_digest(&bytes))
}

/// Per name: name, NUL, `sha256:` digest or `refused`, newline; `None` without a member. Uses the
/// reader's own enumeration ([`crate::state_reader::session_handoffs::keyed_handoff_names`], at
/// most 64 names), so the disclosure is never narrower than the read.
fn family_digest(project_root: &Path) -> Option<String> {
    use crate::state_reader::session_handoffs::{keyed_handoff_names, read_keyed_handoff_text};
    let planning = project_root.join(".planning");
    let names = keyed_handoff_names(&planning);
    if names.is_empty() {
        return None;
    }
    let mut manifest: Vec<u8> = Vec::new();
    for name in &names {
        manifest.extend_from_slice(name.as_bytes());
        manifest.push(0);
        match read_keyed_handoff_text(&planning.join(name)) {
            Some(text) => {
                manifest
                    .extend_from_slice(crate::journal::sha256_digest(text.as_bytes()).as_bytes());
            }
            None => manifest.extend_from_slice(b"refused"),
        }
        manifest.push(b'\n');
    }
    Some(crate::journal::sha256_digest(&manifest))
}

fn input_digest(project_root: &Path, relative: &str) -> Option<String> {
    if relative == KEYED_HANDOFF_FAMILY {
        family_digest(project_root)
    } else {
        file_digest(project_root, relative)
    }
}

/// Snapshot for `record_opt_in`. Reads bytes, so a non-UTF-8 file still digests instead of reading
/// as absent.
pub fn current_prompt_inputs(project_root: &Path) -> Vec<PromptInput> {
    DISCLOSED_PROMPT_INPUTS
        .iter()
        .map(|(relative, _profile)| PromptInput {
            path: (*relative).to_string(),
            digest: input_digest(project_root, relative),
            extra: Default::default(),
        })
        .collect()
}

/// Why a recorded opt-in does not cover what would reach a prompt. Every variant means re-confirm;
/// they exist to show the reason. Nothing on the launcher path consults it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptInDrift {
    /// The record has an empty `prompt_inputs`: no list was shown, so it is no informed approval.
    NothingDisclosed,
    /// A digest without `sha256:`. Matched on that, not on `fnv1a64:`: a fixture in `config.rs`
    /// carries `fnv1a:`, which an exact legacy match would miss.
    LegacyDigest { path: String, digest: String },
    /// A file this build would read has no entry in the record, so the user never approved it.
    Undisclosed { path: String },
    /// The bytes changed, appeared, or vanished since opt-in.
    Changed { path: String },
}

impl OptInDrift {
    /// One line naming the file and what happened, to tell the user why a new confirmation is
    /// asked.
    pub fn describe(&self) -> String {
        match self {
            OptInDrift::NothingDisclosed => "this opt-in predates the prompt-input disclosure, \
                 so it never listed which files' bytes reach a prompt"
                .to_string(),
            OptInDrift::LegacyDigest { path, .. } => format!(
                "`{path}` was recorded with a legacy digest that is not a security control, \
                 so it cannot be compared across hash families"
            ),
            OptInDrift::Undisclosed { path } => format!(
                "`{path}` can reach a prompt but was not disclosed when this opt-in was recorded"
            ),
            OptInDrift::Changed { path } => {
                format!("`{path}` no longer matches the bytes recorded at opt-in")
            }
        }
    }
}

/// `Some` means re-confirm. No caller in this build; one would belong at the spawn gate, not at
/// render time, so a screen left open during a `git pull` cannot approve changed bytes.
pub fn check_prompt_input_drift(project_root: &Path, opt_in: &DriverOptIn) -> Option<OptInDrift> {
    if opt_in.prompt_inputs.is_empty() {
        return Some(OptInDrift::NothingDisclosed);
    }

    // Legacy digests first, so a hash family this binary does not compute never reaches the
    // equality test.
    for recorded in &opt_in.prompt_inputs {
        if let Some(digest) = &recorded.digest {
            if !digest.starts_with("sha256:") {
                return Some(OptInDrift::LegacyDigest {
                    path: recorded.path.clone(),
                    digest: digest.clone(),
                });
            }
        }
    }

    for (relative, _profile) in DISCLOSED_PROMPT_INPUTS {
        let Some(recorded) = opt_in
            .prompt_inputs
            .iter()
            .find(|entry| entry.path == *relative)
        else {
            return Some(OptInDrift::Undisclosed {
                path: (*relative).to_string(),
            });
        };

        if recorded.digest != input_digest(project_root, relative) {
            return Some(OptInDrift::Changed {
                path: (*relative).to_string(),
            });
        }
    }

    None
}

/// The record is removed, not marked "revoked": the gate only asks whether one exists. Does not
/// persist.
pub fn clear_opt_in(config: &mut Config, alias: &str) -> Result<()> {
    let Some(entry) = config.projects.get_mut(alias) else {
        // Carrier built here, not taken as the parameter: see [`record_opt_in`]'s matching site.
        return Err(project_not_found(
            &crate::text::Untrusted::from_untrusted_source(alias.to_string()),
        ));
    };
    entry.driver_opt_in = None;
    Ok(())
}

/// **Not a gate**: no launch depends on the record, it feeds only `launcher::push::policy_for` (PR
/// caps and defaults). An unregistered alias answers `false`.
pub fn is_opted_in(config: &Config, alias: &str) -> bool {
    config
        .projects
        .get(alias)
        .is_some_and(|entry| entry.driver_opt_in.is_some())
}

/// UI-side maps are cleaned by `ui::screens::delete_confirm::do_remove_project` and
/// `App::prune_driver_maps`. The [`LegacyRegistryKey`] lets any entry in the file be named and
/// never printed raw.
pub fn remove_project(config: &mut Config, key: &LegacyRegistryKey) -> Result<()> {
    // RAW: this is the lookup and the removal. `config.projects` is keyed by
    // exactly these bytes.
    if config
        .projects
        .remove(key.as_raw_for_lookup_only())
        .is_none()
    {
        // ESCAPED, at the one producer, which takes the carrier.
        return Err(project_not_found(key.as_untrusted()));
    }
    Ok(())
}

/// List all registered projects sorted by alias.
pub fn list_projects(config: &Config) -> Vec<(&String, &RegisteredProject)> {
    let mut projects: Vec<_> = config.projects.iter().collect();
    projects.sort_by_key(|(alias, _)| alias.to_lowercase());
    projects
}

fn canon_or_raw(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Files whose presence directly inside `.planning/` marks a GSD project root.
pub const GSD_PLANNING_MARKERS: [&str; 4] = ["STATE.md", "ROADMAP.md", "PROJECT.md", "config.json"];

/// The `.planning/` folder alone is not enough: gsd-meta-manager writes `.planning/meta-manager/`
/// itself. Manual [`add_project`] deliberately skips this: the user may be about to run
/// `/gsd:new-project`.
pub fn is_gsd_project_root(root: &Path) -> bool {
    let planning = root.join(".planning");
    planning.is_dir()
        && GSD_PLANNING_MARKERS
            .iter()
            .any(|marker| planning.join(marker).is_file())
}

/// `None` (guard disabled) for an empty or relative path or `/`: such a prefix would refuse every
/// root.
fn temp_guard_root(raw: &Path) -> Option<PathBuf> {
    let canon = canon_or_raw(raw);
    (canon.is_absolute() && canon.parent().is_some()).then_some(canon)
}

/// `TMPDIR` respected, `None` when degenerate. Canonicalized because macOS `/var` links to
/// `/private/var` and session cwds arrive canonical.
pub fn system_temp_root() -> Option<PathBuf> {
    temp_guard_root(&std::env::temp_dir())
}

/// `root` lies under `temp_root`. [`Path::starts_with`] compares component-wise,
/// so `/tmpfoo/x` is not under `/tmp`. `None` disables the guard.
fn is_under_temp_root(root: &Path, temp_root: Option<&Path>) -> bool {
    temp_root.is_some_and(|t| root.starts_with(t))
}

/// The app subdirectory of the platform data dir that holds everything
/// gsd-meta-manager creates for itself (`dirs::data_local_dir()/gsd-meta-manager`).
const GSDMM_DATA_SUBDIR: &str = "gsd-meta-manager";

/// One-off clones, driver state and push mirrors, envelope ledgers. Mirrors
/// `oneoff::store::oneoff_root`, `launcher::config_dir::driver_root` and `envelope::envelope_root`,
/// not callable here; `the_guard_names_the_trees_the_run_locators_use` pins the names.
const GSDMM_RUN_TREES: [&str; 3] = ["oneoff", "driver", "envelope"];

/// The canonical real `dirs::data_local_dir()/gsd-meta-manager`, or `None`
/// without a platform data dir.
pub(crate) fn gsdmm_data_root() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| canon_or_raw(&d.join(GSDMM_DATA_SUBDIR)))
}

/// A `gsd-meta-manager` component followed by one of [`GSDMM_RUN_TREES`] (catches a relocated data
/// dir), or below `data_root` (catches a symlinked app dir). `GSD_MM_ENVELOPE_ROOT` is deliberately
/// not consulted: a stray override must not make real projects unregistrable.
pub(crate) fn is_in_gsdmm_data_dir(root: &Path, data_root: Option<&Path>) -> bool {
    use std::path::Component;
    let names: Vec<&std::ffi::OsStr> = root
        .components()
        .filter_map(|c| match c {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let structural = names.windows(2).any(|pair| {
        pair[0] == GSDMM_DATA_SUBDIR && GSDMM_RUN_TREES.iter().any(|tree| pair[1] == *tree)
    });
    structural || data_root.is_some_and(|data| root.starts_with(data))
}

/// From the lowercased file name. A folder name was not typed by the user, so disallowed characters
/// become `-` (collapsed, trimmed) instead of refusing a real project; an empty result is
/// `"project"`. Still passes [`Alias::new`] at the call site.
pub(crate) fn derive_alias(path: &Path) -> String {
    let sanitized = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_lowercase())
        .map(|s| {
            let mut out = String::with_capacity(s.len());
            for c in s.chars() {
                if crate::text::is_identity_char(c) {
                    out.push(c);
                } else if !out.ends_with('-') {
                    out.push('-');
                }
            }
            out.trim_matches('-').to_string()
        })
        .filter(|s| !s.is_empty())
        .filter(|s| s.chars().any(|c| c.is_ascii_alphanumeric()));

    sanitized.unwrap_or_else(|| "project".to_string())
}

/// `base` if free, else `base-2` up to `base-999`.
pub(crate) fn unique_alias(config: &Config, base: &str) -> String {
    if !config.projects.contains_key(base) {
        return base.to_string();
    }
    for n in 2..1000 {
        let candidate = format!("{}-{}", base, n);
        if !config.projects.contains_key(&candidate) {
            return candidate;
        }
    }
    format!("{}-{}", base, chrono::Utc::now().timestamp())
}

/// Auto-discovery only; `cwd` is canonical, `None` skips the session. In order:
/// 1. In a git linked worktree: its MAIN worktree.
/// 2. A `.claude/worktrees/agent-*` segment git does not recognize: the prefix before the outermost
///    one, unless that is itself a linked worktree.
/// 3. Under a registered project's `.claude/worktrees/`: skip.
/// 4. `cwd` itself; a subdirectory of a main worktree is not walked up.
fn discovery_root(cwd: &Path, registered: &HashSet<PathBuf>) -> Option<PathBuf> {
    // `debug`, not `warn`: the poll runs every ~5s.
    if let Some(main_worktree) = linked_worktree_main(cwd) {
        tracing::debug!(
            path = %cwd.display(),
            main_worktree = %main_worktree.display(),
            "auto-register: session in a git linked worktree resolves to its main worktree",
        );
        return Some(canon_or_raw(&main_worktree));
    }
    if let Some(prefix) = crate::agents::worktrees::claude_agent_worktree_prefix(cwd) {
        // An empty prefix (a relative cwd that failed to canonicalize) names no project; skip
        // rather than register the agent-shaped cwd itself.
        if prefix.as_os_str().is_empty() {
            tracing::debug!(
                path = %cwd.display(),
                "auto-register: skipping .claude/worktrees path with no project prefix",
            );
            return None;
        }
        if let Some(main_worktree) = linked_worktree_main(&prefix) {
            tracing::debug!(
                path = %cwd.display(),
                prefix = %prefix.display(),
                main_worktree = %main_worktree.display(),
                "auto-register: skipping .claude/worktrees path whose prefix is a linked worktree",
            );
            return None;
        }
        return Some(canon_or_raw(&prefix));
    }
    if registered
        .iter()
        .any(|p| crate::agents::worktrees::path_under_claude_worktrees(p, cwd))
    {
        tracing::debug!(
            path = %cwd.display(),
            "auto-register: skipping .claude/worktrees path under a registered project",
        );
        return None;
    }
    Some(cwd.to_path_buf())
}

/// Each Claude or Codex session's `working_dir` is resolved by [`discovery_root`]; the root must
/// pass [`is_gsd_project_root`], be outside [`system_temp_root`] and [`is_in_gsdmm_data_dir`], and
/// be unregistered.
/// Returns the new `(alias, root)` pairs; the caller persists the config and starts watchers.
pub fn auto_register_from_sessions(
    config: &mut Config,
    sessions: &[ClaudeSession],
) -> Vec<(String, PathBuf)> {
    let temp_root = system_temp_root();
    auto_register_from_sessions_with_temp_root(config, sessions, temp_root.as_deref())
}

/// Temp-dir guard root as a parameter, so tests (fixtures live under the temp dir) can pass `None`
/// without mutating `TMPDIR`. The marker and data-dir rules always apply.
pub fn auto_register_from_sessions_with_temp_root(
    config: &mut Config,
    sessions: &[ClaudeSession],
    temp_root: Option<&Path>,
) -> Vec<(String, PathBuf)> {
    let registered: HashSet<PathBuf> = config
        .projects
        .values()
        .map(|p| canon_or_raw(&p.path))
        .collect();

    let mut seen_this_pass: HashSet<PathBuf> = HashSet::new();
    let mut added: Vec<(String, PathBuf)> = Vec::new();
    // Once per call: a canonicalize per poll, not per session.
    let data_root = gsdmm_data_root();

    for session in sessions {
        let canonical = canon_or_raw(&session.working_dir);
        if registered.contains(&canonical) {
            continue;
        }

        // A git linked worktree is never registered itself: it resolves to its main worktree, which
        // registers instead.
        let Some(root) = discovery_root(&canonical, &registered) else {
            continue;
        };
        // No `.planning/` at all stays a silent skip: it fires for every
        // non-GSD session on every poll.
        if !root.join(".planning").is_dir() {
            continue;
        }
        if !is_gsd_project_root(&root) {
            tracing::debug!(
                root = %root.display(),
                "auto-register: skipping root whose .planning/ holds no GSD marker",
            );
            continue;
        }
        if is_under_temp_root(&root, temp_root) {
            tracing::debug!(
                root = %root.display(),
                temp_root = ?temp_root,
                "auto-register: skipping root under the system temp dir",
            );
            continue;
        }
        if is_in_gsdmm_data_dir(&root, data_root.as_deref()) {
            tracing::debug!(
                root = %root.display(),
                data_root = ?data_root,
                "auto-register: skipping root inside gsd-meta-manager's own data dir",
            );
            continue;
        }
        if registered.contains(&root) || !seen_this_pass.insert(root.clone()) {
            continue;
        }
        // `add_project` would refuse a linked worktree anyway; this pre-check keeps an `add_project
        // failed` warning off every ~5s poll.
        if root != canonical
            && (linked_worktree_main(&root).is_some()
                || crate::agents::worktrees::has_claude_agent_worktree_segment(&root)
                || registered
                    .iter()
                    .any(|p| crate::agents::worktrees::path_under_claude_worktrees(p, &root)))
        {
            tracing::debug!(
                path = %canonical.display(),
                root = %root.display(),
                "auto-register: skipping resolved root that is itself a worktree",
            );
            continue;
        }
        let base = derive_alias(&root);
        let alias = unique_alias(config, &base);

        // Judged like a typed alias: a folder name with format characters (real for some scripts)
        // is skipped and registers only under an alias the user chooses.
        let alias = match Alias::new(&alias) {
            Ok(alias) => alias,
            Err(refusal) => {
                tracing::warn!(
                    alias = %alias,
                    path = %root.display(),
                    error = %refusal,
                    "auto-register: alias refused",
                );
                continue;
            }
        };

        if let Err(e) = add_project(config, &alias, &root) {
            // RAW (`as_str`): a log line is a machine record and has to carry the bytes used as the
            // key.
            tracing::warn!(
                alias = %alias.as_str(),
                path = %root.display(),
                error = %e,
                "auto-register: add_project failed",
            );
            continue;
        }
        let alias = alias.as_str().to_string();
        added.push((alias, root));
    }

    added
}

/// Why [`prune_worktree_entries`] removed a registry entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneReason {
    /// The path exists and is a git linked worktree of `main_worktree`.
    LinkedWorktree { main_worktree: PathBuf },
    /// The path is missing and shaped like an agent worktree (`.claude/worktrees/agent-*`, or under
    /// another registered project's `.claude/worktrees/`).
    MissingAgentWorktree,
}

/// One registry entry removed by [`prune_worktree_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrunedEntry {
    /// The registry key, raw.
    pub alias: String,
    pub path: PathBuf,
    pub reason: PruneReason,
}

/// Returns the removed entries alias-sorted; does NOT save. Each is judged against the ORIGINAL
/// set. Other missing paths are kept (a temporarily unmounted project must survive).
pub fn prune_worktree_entries(config: &mut Config) -> Vec<PrunedEntry> {
    let originals = entries_with_canonical_paths(config);
    let mut pruned: Vec<PrunedEntry> = Vec::new();
    for (alias, path, _) in &originals {
        if let Some(reason) = prune_reason(alias, path, || originals.clone()) {
            pruned.push(PrunedEntry {
                alias: alias.clone(),
                path: path.clone(),
                reason,
            });
        }
    }

    for entry in &pruned {
        config.projects.remove(&entry.alias);
    }
    pruned.sort_by(|a, b| a.alias.cmp(&b.alias));
    pruned
}

/// Whether [`prune_worktree_entries`] would remove `alias`, touching no other project's folder
/// while this one exists (the launch target is probed before the first frame).
pub fn is_prunable_worktree_entry(config: &Config, alias: &str) -> bool {
    config.projects.get(alias).is_some_and(|project| {
        prune_reason(alias, &project.path, || {
            entries_with_canonical_paths(config)
        })
        .is_some()
    })
}

/// `(alias, raw path, canonical path)` of every entry.
type EntryPaths = Vec<(String, PathBuf, PathBuf)>;

fn entries_with_canonical_paths(config: &Config) -> EntryPaths {
    config
        .projects
        .iter()
        .map(|(alias, p)| (alias.clone(), p.path.clone(), canon_or_raw(&p.path)))
        .collect()
}

/// Why the entry `alias` at `path` is to be pruned, or `None` to keep it. `all`
/// is asked for only when `path` is missing.
fn prune_reason(alias: &str, path: &Path, all: impl FnOnce() -> EntryPaths) -> Option<PruneReason> {
    if path.exists() {
        return linked_worktree_main(path)
            .map(|main_worktree| PruneReason::LinkedWorktree { main_worktree });
    }
    let under_other = all().iter().any(|(other, raw, canonical)| {
        other != alias
            && (crate::agents::worktrees::path_under_claude_worktrees(raw, path)
                || crate::agents::worktrees::path_under_claude_worktrees(canonical, path))
    });
    (under_other || crate::agents::worktrees::has_claude_agent_worktree_segment(path))
        .then_some(PruneReason::MissingAgentWorktree)
}

/// Saves once if anything was pruned. Not inside `load_config`: envelope hook paths call that and
/// must never write the config under a running TUI. A save failure is logged, not fatal: a
/// read-only config must not block startup.
pub fn load_config_pruning_worktrees(path: &Path) -> Result<(Config, Vec<PrunedEntry>)> {
    let mut config = crate::config::load_config(path)?;
    let pruned = prune_worktree_entries(&mut config);
    if !pruned.is_empty() {
        for entry in &pruned {
            let reason = match &entry.reason {
                PruneReason::LinkedWorktree { main_worktree } => {
                    format!("git linked worktree of {}", main_worktree.display())
                }
                PruneReason::MissingAgentWorktree => "missing agent worktree".to_string(),
            };
            // RAW alias: a log line is a machine record (see
            // `auto_register_from_sessions`).
            tracing::warn!(
                alias = %entry.alias,
                path = %entry.path.display(),
                reason = %reason,
                "registry: pruned worktree entry from config",
            );
        }
        if let Err(e) = crate::config::save_config(&config, path) {
            tracing::warn!(
                path = %path.display(),
                error = %e,
                "registry: failed to save config after pruning worktree entries",
            );
        }
    }
    Ok((config, pruned))
}

/// A FAKE linked-worktree layout built with `std::fs` alone, for any in-source test module: none
/// may spawn (`tests/spawn_seam_guard.rs`).
#[cfg(test)]
pub(crate) mod worktree_fixture {
    use std::path::{Path, PathBuf};

    /// `main/` (`.git/worktrees/agent-x/commondir` = `../..`, `.planning/`) and
    /// `main/.claude/worktrees/agent-x/` (absolute gitfile, `.planning/`). Returns canonical
    /// `(main, worktree)`.
    pub(crate) fn fake_linked_worktree(root: &Path) -> (PathBuf, PathBuf) {
        let root = root.canonicalize().expect("canonical root");
        let main = root.join("main");
        make_gsd_project(&main);
        let worktree = add_fake_worktree(&main, "agent-x");
        (main, worktree)
    }

    /// `dir/.planning/STATE.md`: a GSD marker, so session auto-registration accepts `dir`.
    pub(crate) fn make_gsd_project(dir: &Path) {
        std::fs::create_dir_all(dir.join(".planning")).unwrap();
        std::fs::write(dir.join(".planning").join("STATE.md"), "state\n").unwrap();
    }

    /// One more fake linked worktree `name` of `main`, with `.planning/` and an absolute gitfile.
    /// Returns it canonical.
    pub(crate) fn add_fake_worktree(main: &Path, name: &str) -> PathBuf {
        let admin = main.join(".git").join("worktrees").join(name);
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        let worktree = main.join(".claude").join("worktrees").join(name);
        // A worktree is a checkout of main, so it carries main's markers too.
        make_gsd_project(&worktree);
        std::fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", admin.display()),
        )
        .unwrap();
        worktree.canonicalize().expect("canonical worktree")
    }
}

#[cfg(test)]
mod linked_worktree_tests {
    use super::worktree_fixture::{fake_linked_worktree, make_gsd_project};
    use super::*;
    use tempfile::tempdir;

    // Fixtures live under the system temp dir, which the public entry refuses, so these tests pass
    // no temp root.
    fn discover(cfg: &mut Config, sessions: &[ClaudeSession]) -> Vec<(String, PathBuf)> {
        auto_register_from_sessions_with_temp_root(cfg, sessions, None)
    }

    fn alias(raw: &str) -> Alias {
        Alias::new(raw).expect("plain test alias")
    }

    fn session(working_dir: PathBuf) -> ClaudeSession {
        ClaudeSession {
            pid: 1,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir,
            start_time: None,
            tty: None,
        }
    }

    /// Both primitives refuse `worktree` with a typed refusal naming `main`.
    fn assert_both_refuse(worktree: &Path, main: &Path) {
        for unchecked in [false, true] {
            let mut cfg = Config::new();
            let err = if unchecked {
                add_project_unchecked(&mut cfg, &alias("agent-x"), worktree)
            } else {
                add_project(&mut cfg, &alias("agent-x"), worktree)
            }
            .expect_err("a linked worktree is refused");
            let refusal = err
                .downcast_ref::<LinkedWorktreeRefusal>()
                .expect("typed refusal");
            assert_eq!(refusal.main_worktree, main);
            assert!(err.to_string().contains(&main.display().to_string()));
            assert!(cfg.projects.is_empty());
        }
    }

    #[test]
    fn an_absolute_gitfile_with_commondir_names_the_main() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        assert_eq!(linked_worktree_main(&worktree), Some(main.clone()));
        assert_eq!(linked_worktree_main(&main), None);
        assert_both_refuse(&worktree, &main);
    }

    #[test]
    fn a_relative_gitfile_resolves_against_the_dot_git_directory() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        std::fs::write(
            worktree.join(".git"),
            "gitdir: ../../../.git/worktrees/agent-x\n",
        )
        .unwrap();
        assert_eq!(linked_worktree_main(&worktree), Some(main.clone()));
        assert_both_refuse(&worktree, &main);
    }

    #[test]
    fn an_admin_dir_without_commondir_or_already_pruned_still_names_the_main() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        let admin = main.join(".git/worktrees/agent-x");
        std::fs::remove_file(admin.join("commondir")).unwrap();
        assert_eq!(linked_worktree_main(&worktree), Some(main.clone()));
        std::fs::remove_dir_all(&admin).unwrap();
        assert_eq!(linked_worktree_main(&worktree), Some(main.clone()));
        assert_both_refuse(&worktree, &main);
    }

    #[test]
    fn a_submodule_gitfile_is_not_a_linked_worktree() {
        let tmp = tempdir().unwrap();
        let (main, _) = fake_linked_worktree(tmp.path());
        std::fs::create_dir_all(main.join(".git/modules/sub")).unwrap();
        let sub = main.join("sub");
        std::fs::create_dir_all(sub.join(".planning")).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
        assert_eq!(linked_worktree_main(&sub), None);
        let mut cfg = Config::new();
        add_project(&mut cfg, &alias("sub"), &sub).expect("a submodule registers");
        assert_eq!(cfg.projects.len(), 1);
    }

    /// Whole repositories whose git folder lies below a folder called `worktrees`: a
    /// submodule at `worktrees/foo`, and a separate git folder.
    #[test]
    fn a_repository_below_a_folder_called_worktrees_is_not_linked() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let superproject = root.join("super");
        let submodule = superproject.join("worktrees/foo");
        let separate = root.join("separate");
        for (folder, git_dir, gitfile) in [
            (
                &submodule,
                superproject.join(".git/modules/worktrees/foo"),
                "../../.git/modules/worktrees/foo".to_string(),
            ),
            (
                &separate,
                root.join("store/worktrees/foo"),
                root.join("store/worktrees/foo").display().to_string(),
            ),
        ] {
            make_gsd_project(folder);
            std::fs::create_dir_all(git_dir.join("objects")).unwrap();
            std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
            std::fs::write(folder.join(".git"), format!("gitdir: {gitfile}\n")).unwrap();
            assert_eq!(linked_worktree_main(folder), None);
            for add in BOTH {
                let mut cfg = Config::new();
                add(&mut cfg, &alias("foo"), folder).expect("a whole repository registers");
                assert!(prune_worktree_entries(&mut cfg).is_empty());
                assert!(cfg.projects.contains_key("foo"));
            }
        }
    }

    type Add = fn(&mut Config, &Alias, &Path) -> Result<()>;
    const BOTH: [Add; 2] = [add_project, add_project_unchecked];

    #[cfg(unix)]
    #[test]
    fn a_registered_folder_gets_no_second_alias() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let folder = root.join("demo");
        make_gsd_project(&folder);
        let link = root.join("link");
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        for add in BOTH {
            for (first, second) in [(&folder, &folder), (&folder, &link), (&link, &folder)] {
                let mut cfg = Config::new();
                add(&mut cfg, &alias("demo"), first).unwrap();
                let err = add(&mut cfg, &alias("other"), second).unwrap_err();
                assert_eq!(
                    err.to_string(),
                    "this project is already registered as 'demo'"
                );
                assert_eq!(cfg.projects.keys().collect::<Vec<_>>(), ["demo"]);
            }
            // A stored alias may hold anything.
            let mut cfg = Config::new();
            cfg.projects
                .insert("de\u{1b}[31mmo".to_string(), entry(folder.clone()));
            let err = add(&mut cfg, &alias("other"), &folder)
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("[31mmo'") && !err.contains('\u{1b}'),
                "{err:?}"
            );
        }
    }

    #[test]
    fn a_plain_non_git_planning_dir_registers_as_before() {
        let tmp = tempdir().unwrap();
        let plain = tmp.path().canonicalize().unwrap().join("plain");
        std::fs::create_dir_all(plain.join(".planning")).unwrap();
        assert_eq!(linked_worktree_main(&plain), None);

        // Manual add accepts a marker-less `.planning/`.
        let mut cfg = Config::new();
        add_project(&mut cfg, &alias("plain"), &plain).expect("registers");
        assert_eq!(cfg.projects.len(), 1);

        make_gsd_project(&plain);
        let mut cfg = Config::new();
        let added = discover(&mut cfg, &[session(plain.clone())]);
        assert_eq!(added, vec![("plain".to_string(), plain)]);
    }

    /// A FIFO `.git` is classified without being opened: opening it would block this test forever.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_dot_git_is_never_opened() {
        let tmp = tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap().join("fifo");
        std::fs::create_dir_all(dir.join(".planning")).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            dir.join(".git"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .expect("mkfifo");
        assert_eq!(linked_worktree_main(&dir), None);
    }

    #[test]
    fn discovery_skips_claude_worktree_shaped_paths_that_are_not_git() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let p = root.join("p");
        std::fs::create_dir_all(p.join(".planning")).unwrap();
        let mut cfg = Config::new();
        add_project(&mut cfg, &alias("p"), &p).unwrap();

        let feature = p.join(".claude/worktrees/feature");
        let stray_agent = root.join("other/.claude/worktrees/agent-y");
        let no_dot = root.join("q/claude/worktrees/agent-z");
        for dir in [&feature, &stray_agent, &no_dot] {
            make_gsd_project(dir);
        }

        let added = discover(
            &mut cfg,
            &[
                session(feature),
                session(stray_agent),
                session(no_dot.clone()),
            ],
        );
        assert_eq!(added, vec![("agent-z".to_string(), no_dot)]);
        assert_eq!(cfg.projects.len(), 2);
    }

    fn entry(path: PathBuf) -> crate::config::RegisteredProject {
        crate::config::RegisteredProject {
            path,
            added: "2026-09-25T00:00:00+00:00".to_string(),
            driver_opt_in: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn prune_removes_worktree_entries_and_keeps_everything_else() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let ttbook = t.join("ttbook");
        std::fs::create_dir_all(ttbook.join(".planning")).unwrap();
        let (main, fake_wt) = fake_linked_worktree(&t);
        let plain = t.join("plain");
        std::fs::create_dir_all(plain.join(".planning")).unwrap();
        let existing_under = ttbook.join(".claude/worktrees/kept-dir");
        std::fs::create_dir_all(existing_under.join(".planning")).unwrap();

        let mut cfg = Config::new();
        for (alias, path) in [
            ("ttbook", ttbook.clone()),
            ("agent-gone", ttbook.join(".claude/worktrees/agent-gone")),
            ("stray", t.join("other/.claude/worktrees/agent-z")),
            ("feature", ttbook.join(".claude/worktrees/feature")),
            ("alpha", PathBuf::from("/nonexistent/projects/alpha")),
            ("fake-wt", fake_wt.clone()),
            ("plain", plain.clone()),
            ("existing-under", existing_under.clone()),
        ] {
            cfg.projects.insert(alias.to_string(), entry(path));
        }

        let pruned = prune_worktree_entries(&mut cfg);
        let summary: Vec<(&str, &PruneReason)> = pruned
            .iter()
            .map(|p| (p.alias.as_str(), &p.reason))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("agent-gone", &PruneReason::MissingAgentWorktree),
                (
                    "fake-wt",
                    &PruneReason::LinkedWorktree {
                        main_worktree: main.clone()
                    }
                ),
                ("feature", &PruneReason::MissingAgentWorktree),
                ("stray", &PruneReason::MissingAgentWorktree),
            ]
        );
        let mut kept: Vec<&str> = cfg.projects.keys().map(String::as_str).collect();
        kept.sort();
        assert_eq!(kept, vec!["alpha", "existing-under", "plain", "ttbook"]);

        // Idempotent.
        assert!(prune_worktree_entries(&mut cfg).is_empty());
    }

    #[test]
    fn the_pruning_loader_saves_once_and_preserves_surviving_fields() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let ttbook = t.join("ttbook");
        std::fs::create_dir_all(ttbook.join(".planning")).unwrap();
        let gone = ttbook.join(".claude/worktrees/agent-ad8ab6d33e06a2f84");
        let json = format!(
            r#"{{
  "version": 2,
  "projects": {{
    "ttbook": {{
      "path": {ttbook},
      "added": "2026-01-04T09:15:00+00:00",
      "driver_opt_in": {{
        "opted_in_at": "2026-07-29T11:59:00Z",
        "claude_md_digest": null,
        "prompt_inputs": []
      }},
      "a_future_key": "kept verbatim"
    }},
    "agent-ad8ab6d33e06a2f84": {{
      "path": {gone},
      "added": "2026-09-01T00:00:00+00:00"
    }}
  }},
  "preferences": {{}}
}}"#,
            ttbook = serde_json::to_string(&ttbook.display().to_string()).unwrap(),
            gone = serde_json::to_string(&gone.display().to_string()).unwrap(),
        );
        let path = t.join("config.json");
        std::fs::write(&path, &json).unwrap();
        let before = crate::config::load_config(&path).unwrap();
        let before_entry = serde_json::to_value(&before.projects["ttbook"]).unwrap();

        let (cfg, pruned) = load_config_pruning_worktrees(&path).unwrap();
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].alias, "agent-ad8ab6d33e06a2f84");
        assert!(!cfg.projects.contains_key("agent-ad8ab6d33e06a2f84"));

        let reread = crate::config::load_config(&path).unwrap();
        assert_eq!(reread.projects.len(), 1);
        assert!(!reread.projects.contains_key("agent-ad8ab6d33e06a2f84"));
        let after_entry = serde_json::to_value(&reread.projects["ttbook"]).unwrap();
        assert_eq!(before_entry, after_entry);
        assert!(reread.projects["ttbook"].driver_opt_in.is_some());
        assert_eq!(
            reread.projects["ttbook"].extra.get("a_future_key"),
            Some(&serde_json::json!("kept verbatim"))
        );

        // Nothing left to prune: the loader does not write.
        let bytes = std::fs::read(&path).unwrap();
        let (_, pruned) = load_config_pruning_worktrees(&path).unwrap();
        assert!(pruned.is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn the_pruning_loader_does_not_create_a_missing_config() {
        let tmp = tempdir().unwrap();
        let path = tmp.path().join("absent/config.json");
        let (cfg, pruned) = load_config_pruning_worktrees(&path).unwrap();
        assert!(cfg.projects.is_empty());
        assert!(pruned.is_empty());
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());
    }
}

/// `std::fs` fixtures only, as this file may not spawn (`tests/spawn_seam_guard.rs`); the real-git
/// counterparts are in `tests/registry_worktree_guard.rs`.
#[cfg(test)]
mod worktree_session_discovery_tests {
    use super::worktree_fixture::{add_fake_worktree, fake_linked_worktree, make_gsd_project};
    use super::*;
    use tempfile::tempdir;

    // Fixtures live under the system temp dir, which the public entry refuses, so these tests pass
    // no temp root.
    fn discover(cfg: &mut Config, sessions: &[ClaudeSession]) -> Vec<(String, PathBuf)> {
        auto_register_from_sessions_with_temp_root(cfg, sessions, None)
    }

    fn session(working_dir: PathBuf) -> ClaudeSession {
        ClaudeSession {
            pid: 1,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir,
            start_time: None,
            tty: None,
        }
    }

    /// No entry is, or sits under, a `.claude/worktrees/` dir, and none classifies as a git linked
    /// worktree.
    fn assert_no_worktree_registered(cfg: &Config) {
        for (alias, entry) in &cfg.projects {
            let path = canon_or_raw(&entry.path);
            let comps: Vec<_> = path.components().map(|c| c.as_os_str()).collect();
            assert!(
                !comps
                    .windows(2)
                    .any(|w| w[0] == ".claude" && w[1] == "worktrees"),
                "{alias} is under .claude/worktrees: {}",
                path.display()
            );
            assert_eq!(
                linked_worktree_main(&path),
                None,
                "{alias} is a linked worktree: {}",
                path.display()
            );
        }
    }

    fn aliases(cfg: &Config) -> Vec<&str> {
        let mut keys: Vec<&str> = cfg.projects.keys().map(String::as_str).collect();
        keys.sort();
        keys
    }

    /// `main` with worktrees agent-x (from the fixture) and agent-1..agent-13;
    /// returns (main, the 13 numbered worktrees).
    fn thirteen_worktrees(root: &Path) -> (PathBuf, Vec<PathBuf>) {
        let (main, _) = fake_linked_worktree(root);
        let worktrees = (1..=13)
            .map(|n| add_fake_worktree(&main, &format!("agent-{n}")))
            .collect();
        (main, worktrees)
    }

    #[test]
    fn thirteen_worktree_sessions_in_one_poll_register_the_main_exactly_once() {
        let tmp = tempdir().unwrap();
        let (main, worktrees) = thirteen_worktrees(tmp.path());
        let mut sessions: Vec<ClaudeSession> = worktrees.iter().cloned().map(session).collect();
        for wt in &worktrees[..3] {
            let sub = wt.join("src");
            std::fs::create_dir_all(&sub).unwrap();
            sessions.push(session(sub));
            sessions.push(session(wt.join(".planning")));
        }

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &sessions);
        assert_eq!(added, vec![("main".to_string(), main.clone())]);
        assert_eq!(aliases(&cfg), vec!["main"]);
        assert!(cfg.projects.keys().all(|k| !k.ends_with("-2")));
        assert_no_worktree_registered(&cfg);

        assert!(discover(&mut cfg, &sessions).is_empty());
        assert_eq!(cfg.projects.len(), 1);
        assert_no_worktree_registered(&cfg);
    }

    #[test]
    fn thirteen_worktree_sessions_split_across_polls_register_the_main_exactly_once() {
        let tmp = tempdir().unwrap();
        let (main, worktrees) = thirteen_worktrees(tmp.path());
        let sessions: Vec<ClaudeSession> = worktrees.iter().cloned().map(session).collect();

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &sessions[..6]);
        assert_eq!(added, vec![("main".to_string(), main)]);
        assert!(discover(&mut cfg, &sessions[6..]).is_empty());
        assert_eq!(aliases(&cfg), vec!["main"]);
        assert_no_worktree_registered(&cfg);
    }

    #[test]
    fn a_main_registered_under_any_alias_and_spelling_makes_worktree_sessions_a_no_op() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        // A non-canonical spelling of main: dedupe must compare canonically.
        let spelled = main.join("..").join("main");
        let mut cfg = Config::new();
        add_project(&mut cfg, &Alias::new("custom").unwrap(), &spelled).unwrap();
        assert_ne!(cfg.projects["custom"].path, main, "stored non-canonical");

        let sub = worktree.join("src");
        std::fs::create_dir_all(&sub).unwrap();
        let added = discover(&mut cfg, &[session(worktree.clone()), session(sub)]);
        assert!(added.is_empty(), "registered again: {added:?}");
        assert_eq!(aliases(&cfg), vec!["custom"]);
        assert_no_worktree_registered(&cfg);
    }

    #[test]
    fn a_main_without_planning_registers_nothing_even_though_its_worktree_has_one() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        std::fs::remove_dir_all(main.join(".planning")).unwrap();
        assert!(worktree.join(".planning").is_dir());
        let sub = worktree.join("src");
        std::fs::create_dir_all(&sub).unwrap();

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &[session(worktree), session(sub)]);
        assert!(added.is_empty(), "registered: {added:?}");
        assert!(cfg.projects.is_empty());
    }

    #[test]
    fn a_deep_subdirectory_of_a_worktree_alone_registers_the_main() {
        let tmp = tempdir().unwrap();
        let (main, worktree) = fake_linked_worktree(tmp.path());
        let deep = worktree.join("src/deep");
        std::fs::create_dir_all(&deep).unwrap();

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &[session(deep)]);
        assert_eq!(added, vec![("main".to_string(), main)]);
        assert_no_worktree_registered(&cfg);
    }

    #[test]
    fn a_non_git_agent_path_falls_back_to_its_claude_worktrees_prefix() {
        let tmp = tempdir().unwrap();
        let proj = tmp.path().canonicalize().unwrap().join("proj");
        make_gsd_project(&proj);
        let gone = proj.join(".claude/worktrees/agent-gone/src");
        let q = proj.join(".claude/worktrees/agent-q");
        make_gsd_project(&q);
        assert!(!gone.exists());

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &[session(gone), session(q)]);
        assert_eq!(added, vec![("proj".to_string(), proj)]);
        assert_eq!(aliases(&cfg), vec!["proj"]);
        assert_no_worktree_registered(&cfg);
    }

    /// A heuristic prefix that is itself a linked worktree registers nothing: no second-level
    /// resolution to its main.
    #[test]
    fn a_heuristic_prefix_that_is_a_linked_worktree_registers_nothing() {
        let tmp = tempdir().unwrap();
        let (main, _) = fake_linked_worktree(tmp.path());
        let admin = main.join(".git/worktrees/wt2");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        let wt2 = main.join("wt2");
        make_gsd_project(&wt2);
        std::fs::write(wt2.join(".git"), format!("gitdir: {}\n", admin.display())).unwrap();
        assert_eq!(linked_worktree_main(&wt2), Some(main.clone()));

        // agent-n's own `.git/` DIRECTORY makes the cwd classify "not linked",
        // so resolution reaches the path heuristic with a linked-worktree prefix.
        let agent_n = wt2.join(".claude/worktrees/agent-n");
        std::fs::create_dir_all(agent_n.join(".git")).unwrap();
        make_gsd_project(&agent_n);
        assert_eq!(linked_worktree_main(&agent_n), None);

        let mut cfg = Config::new();
        let added = discover(&mut cfg, &[session(agent_n)]);
        assert!(added.is_empty(), "registered: {added:?}");
        assert!(cfg.projects.is_empty());
    }
}

/// `std::fs` only and no env mutation (tests run in parallel), which is why the temp root is a
/// parameter.
#[cfg(test)]
mod gsd_root_guard_tests {
    use super::worktree_fixture::make_gsd_project;
    use super::*;
    use tempfile::tempdir;

    fn session(working_dir: PathBuf) -> ClaudeSession {
        ClaudeSession {
            pid: 1,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir,
            start_time: None,
            tty: None,
        }
    }

    /// Only gsd-meta-manager's own state under `.planning/meta-manager/`.
    fn make_meta_manager_only_root(root: &Path) {
        let run = root.join(".planning/meta-manager/drivers/run-1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("DIRECTION.md"), "direction\n").unwrap();
    }

    #[test]
    fn each_marker_alone_makes_a_gsd_project_root() {
        for marker in GSD_PLANNING_MARKERS {
            let dir = tempdir().unwrap();
            std::fs::create_dir(dir.path().join(".planning")).unwrap();
            std::fs::write(dir.path().join(".planning").join(marker), "x").unwrap();
            assert!(is_gsd_project_root(dir.path()), "{marker} must mark a root");
        }
    }

    #[test]
    fn a_folder_without_a_marker_is_not_a_gsd_project_root() {
        let none = tempdir().unwrap();
        assert!(!is_gsd_project_root(none.path()), "no .planning/");

        let empty = tempdir().unwrap();
        std::fs::create_dir(empty.path().join(".planning")).unwrap();
        assert!(!is_gsd_project_root(empty.path()), "empty .planning/");

        let own_state = tempdir().unwrap();
        make_meta_manager_only_root(own_state.path());
        assert!(!is_gsd_project_root(own_state.path()), "meta-manager only");

        let dir_marker = tempdir().unwrap();
        std::fs::create_dir_all(dir_marker.path().join(".planning/STATE.md")).unwrap();
        assert!(!is_gsd_project_root(dir_marker.path()), "STATE.md is a dir");
    }

    #[test]
    fn a_meta_manager_only_root_is_never_registered_even_with_the_temp_guard_off() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        make_meta_manager_only_root(&root);

        let mut cfg = Config::new();
        let added = auto_register_from_sessions_with_temp_root(&mut cfg, &[session(root)], None);
        assert!(added.is_empty(), "registered: {added:?}");
        assert!(cfg.projects.is_empty());
    }

    #[test]
    fn a_marked_root_under_the_temp_root_is_refused_and_registers_without_it() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let proj = t.join("proj");
        make_gsd_project(&proj);

        let mut cfg = Config::new();
        let added = auto_register_from_sessions_with_temp_root(
            &mut cfg,
            &[session(proj.clone())],
            Some(&t),
        );
        assert!(
            added.is_empty(),
            "registered under the temp root: {added:?}"
        );
        assert!(cfg.projects.is_empty());

        let added =
            auto_register_from_sessions_with_temp_root(&mut cfg, &[session(proj.clone())], None);
        assert_eq!(added, vec![("proj".to_string(), proj)]);
    }

    #[test]
    fn the_temp_root_comparison_is_component_wise() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let temp_root = t.join("tmp");
        let sibling = t.join("tmpfoo/proj");
        let itself = temp_root.clone();
        let nested = temp_root.join("a/proj");
        for dir in [&sibling, &itself, &nested] {
            make_gsd_project(dir);
        }

        let mut cfg = Config::new();
        let added = auto_register_from_sessions_with_temp_root(
            &mut cfg,
            &[session(sibling.clone()), session(itself), session(nested)],
            Some(&temp_root),
        );
        assert_eq!(added, vec![("proj".to_string(), sibling)]);
    }

    /// A worktree cwd under the temp root whose main lies elsewhere still
    /// registers its main: the guard judges the RESOLVED root.
    #[test]
    fn the_temp_guard_judges_the_resolved_root_not_the_session_cwd() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let (main, worktree) = super::worktree_fixture::fake_linked_worktree(&t);
        let elsewhere = t.join("not-the-temp-root");
        std::fs::create_dir_all(&elsewhere).unwrap();

        let mut cfg = Config::new();
        let added = auto_register_from_sessions_with_temp_root(
            &mut cfg,
            &[session(worktree)],
            Some(&elsewhere),
        );
        assert_eq!(added, vec![("main".to_string(), main)]);
    }

    #[test]
    fn the_public_entry_refuses_a_marked_root_under_the_real_temp_dir() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        make_gsd_project(&root);
        let temp_root = system_temp_root().expect("this machine has a usable temp dir");
        assert!(root.starts_with(&temp_root), "fixture must sit under it");

        let mut cfg = Config::new();
        let added = auto_register_from_sessions(&mut cfg, &[session(root)]);
        assert!(added.is_empty(), "registered: {added:?}");
        assert!(cfg.projects.is_empty());
    }

    #[test]
    fn a_degenerate_temp_dir_disables_the_guard() {
        assert_eq!(temp_guard_root(Path::new("")), None);
        assert_eq!(temp_guard_root(Path::new("/")), None);
        assert_eq!(
            temp_guard_root(Path::new("definitely/not/an/existing/relative/path")),
            None
        );
        let tmp = tempdir().unwrap();
        assert_eq!(
            temp_guard_root(tmp.path()),
            Some(tmp.path().canonicalize().unwrap())
        );
        assert!(!is_under_temp_root(Path::new("/anything"), None));
    }

    /// A `.planning/ROADMAP.md` at `dir`, as a one-off clone of a real project has.
    fn make_roadmap_project(dir: &Path) {
        std::fs::create_dir_all(dir.join(".planning")).unwrap();
        std::fs::write(dir.join(".planning/ROADMAP.md"), "roadmap\n").unwrap();
    }

    #[test]
    fn a_session_in_a_one_off_or_driver_tree_is_never_auto_registered() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let data = t.join("data/gsd-meta-manager");
        let roots = [
            data.join("oneoff/abcd1234/oneoff-261125-x/work"),
            data.join("oneoff/abcd1234/oneoff-261125-x/land/1/work"),
            data.join("driver/abcd1234/run-1/mirror"),
            data.join("envelope/proj"),
        ];
        for root in &roots {
            make_roadmap_project(root);
        }

        let mut cfg = Config::new();
        let sessions: Vec<ClaudeSession> = roots.iter().cloned().map(session).collect();
        let added = auto_register_from_sessions_with_temp_root(&mut cfg, &sessions, None);
        assert!(added.is_empty(), "registered: {added:?}");
        assert!(cfg.projects.is_empty());
    }

    #[test]
    fn a_project_merely_named_like_gsd_meta_manager_still_registers() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        for (root, alias) in [
            (t.join("src/gsd-meta-manager"), "gsd-meta-manager"),
            (t.join("gsd-meta-manager-x/oneoff/p"), "p"),
            (t.join("oneoff/gsd-meta-manager/p"), "p"),
        ] {
            make_roadmap_project(&root);
            let mut cfg = Config::new();
            let added = auto_register_from_sessions_with_temp_root(
                &mut cfg,
                &[session(root.clone())],
                None,
            );
            assert_eq!(added, vec![(alias.to_string(), root)]);
        }
    }

    #[test]
    fn the_real_data_dir_guard_is_component_wise() {
        let tmp = tempdir().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        let data = t.join("relocated");
        assert!(is_in_gsdmm_data_dir(&data, Some(&data)));
        assert!(is_in_gsdmm_data_dir(&data.join("x/work"), Some(&data)));
        assert!(!is_in_gsdmm_data_dir(&t.join("relocated-2/p"), Some(&data)));
        assert!(!is_in_gsdmm_data_dir(&t.join("other/p"), Some(&data)));
        assert!(!is_in_gsdmm_data_dir(&t.join("other/p"), None));
    }

    /// The guard's tree names are the ones the run locators create, so renaming
    /// a locator breaks this test rather than silently disabling the guard.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_guard_names_the_trees_the_run_locators_use() {
        let oneoff = crate::oneoff::store::oneoff_root().expect("this machine has a data dir");
        let driver =
            crate::launcher::config_dir::driver_root().expect("this machine has a data dir");
        for tree in [oneoff, driver] {
            assert!(
                is_in_gsdmm_data_dir(&tree.join("abcd1234/run-1/work"), None),
                "{} is not recognized by the data-dir guard",
                tree.display()
            );
        }
    }

    #[test]
    fn manual_add_still_accepts_a_markerless_planning_dir_under_the_temp_dir() {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(root.join(".planning")).unwrap();

        let mut cfg = Config::new();
        add_project(&mut cfg, &Alias::new("manual").unwrap(), &root).expect("manual add");
        assert_eq!(cfg.projects.len(), 1);
    }
}

#[cfg(test)]
mod tests {
    use super::worktree_fixture::make_gsd_project;
    use super::*;
    use std::path::PathBuf;
    use tempfile::tempdir;

    // Fixtures live under the system temp dir, which the public entry refuses, so these tests pass
    // no temp root.
    fn discover(cfg: &mut Config, sessions: &[ClaudeSession]) -> Vec<(String, PathBuf)> {
        auto_register_from_sessions_with_temp_root(cfg, sessions, None)
    }

    fn make_session(working_dir: PathBuf) -> ClaudeSession {
        ClaudeSession {
            pid: 1,
            kind: crate::session_detector::SessionKind::Claude,
            session_id: None,
            working_dir,
            start_time: None,
            tty: None,
        }
    }

    fn empty_config() -> Config {
        Config::new()
    }

    /// A fixture alias, judged the way a real one is.
    fn visible(raw: &str) -> Alias {
        Alias::new(raw).expect("a visible test alias")
    }

    /// `display_identity` is idempotent: an outer escape over `Display for AliasRefusal`, which
    /// escapes at the producer, changes nothing, so `shown()` is safe on input another render site
    /// already escaped.
    #[test]
    fn escaping_an_already_escaped_identity_changes_nothing() {
        use crate::test_support::{DEGENERATE, LOOK_ALIKE_PAIRS};
        use crate::text::display_identity;

        let corpus: Vec<String> = DEGENERATE
            .iter()
            .map(|s| (*s).to_string())
            .chain(
                LOOK_ALIKE_PAIRS
                    .iter()
                    .flat_map(|(clean, hostile)| [(*clean).to_string(), (*hostile).to_string()]),
            )
            .collect();

        assert!(
            !corpus.is_empty(),
            "the imported fixtures are empty, so this pin asserts nothing"
        );

        // Non-vacuity: at least one fixture must actually BE escaped, or
        // idempotence would be the trivial identity over unchanged strings.
        assert!(
            corpus.iter().any(|raw| display_identity(raw) != *raw),
            "no imported fixture is changed by display_identity, so an \
             idempotence pin over them would hold for a function that did \
             nothing at all"
        );

        for raw in &corpus {
            let once = display_identity(raw);
            let twice = display_identity(&once);
            assert_eq!(
                once, twice,
                "display_identity is not idempotent over {raw:?}: one pass gives \
                 {once:?} and a second gives {twice:?}. Removing the duplicate \
                 outer escape at main.rs's former judged_alias_or_exit would then be a \
                 behaviour CHANGE rather than a de-duplication."
            );
        }
    }

    /// `..` and `.` are the only values that pass the alphabet clause and fail the path-component
    /// one, [`AliasRefusal::NotPlainComponent`]: the alphabet does not subsume it.
    #[test]
    fn the_two_values_that_still_reach_not_plain_component_still_reach_it() {
        for raw in ["..", "."] {
            let refusal = Alias::new(raw).expect_err(
                "a value that cannot name a directory of its own must not become \
                 a registry key — that mismatch is WR-06's falsehood generator",
            );
            assert!(
                matches!(refusal, AliasRefusal::NotPlainComponent { .. }),
                "{raw:?} must be refused as NOT-A-PLAIN-COMPONENT and not by some \
                 clause above it. If this now reports OutsideIdentityAlphabet, \
                 D-19-2's alphabet clause has SUBSUMED the structural clause — \
                 and 21-19 truth 3, which claims the two are independent, is \
                 false. Got: {refusal:?}"
            );
            let message = refusal.to_string();
            assert!(
                message.contains(raw),
                "the refusal must name the value it refused, or the user is told \
                 no without being told about what. Got: {message}"
            );
        }

        // A value outside the alphabet is refused by the alphabet clause, above this one: its
        // message carries the trade-off and the way out.
        let outside = Alias::new("d\u{e9}mo").expect_err("a non-ASCII alias is refused");
        assert!(
            matches!(outside, AliasRefusal::OutsideIdentityAlphabet { .. }),
            "a non-ASCII alias must read the message that names the trade and the \
             `remove` recovery route, not the structural one. Got: {outside:?}"
        );
    }

    /// The one producer escapes, so printing `{refusal}` is safe; asserted against the type, so a
    /// new echo inherits it.
    #[test]
    fn a_refusal_never_carries_an_invisible_character_into_its_own_message() {
        use crate::test_support::LOOK_ALIKE_PAIRS;

        let mut refusals_seen = 0;
        for (_, hostile) in LOOK_ALIKE_PAIRS {
            let refusal = Alias::new(hostile).expect_err("a look-alike is refused");
            refusals_seen += 1;
            let message = refusal.to_string();
            let invisible: Vec<char> = message
                .chars()
                .filter(|c| crate::text::is_invisible_formatting_char(*c))
                .collect();
            assert!(
                invisible.is_empty(),
                "the refusal for {hostile:?} carried {invisible:?} into its own \
                 message. A refusal that reports an invisible character by \
                 emitting one lets the rejected value edit the sentence \
                 explaining why it was rejected. Message: {message}"
            );
            assert!(
                message.contains("U+"),
                "the refusal for {hostile:?} must name the offending code point in \
                 THIS project's notation, produced by THIS project's derived \
                 class — not by `str`'s Debug impl, whose escaping is a \
                 standard-library table no test here pins. Message: {message}"
            );
        }
        assert!(
            refusals_seen > 0,
            "no look-alike fixture produced a refusal, so this test asserted nothing"
        );
    }

    /// Derived from [`crate::text::strip_terminal_controls`], the only place the class is written
    /// down: a character is in it exactly when stripping changes it.
    fn is_terminal_control_char(c: char) -> bool {
        let mut buf = [0u8; 4];
        let one: &str = c.encode_utf8(&mut buf);
        crate::text::strip_terminal_controls(one) != one
    }

    /// A registry holding exactly `key`, built without [`Alias::new`], whose alphabet refuses these
    /// values.
    fn config_holding(key: &str) -> Config {
        let mut config = Config::new();
        config.projects.insert(
            key.to_string(),
            RegisteredProject {
                path: PathBuf::from("/tmp"),
                added: "2026-01-01T00:00:00Z".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        config
    }

    /// Every message the `remove` path and the opt-in functions produce for one
    /// value, as `(subject name, message)`.
    fn messages_for(value: &str) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();

        // The real `Remove` path, BOTH halves. The MISS needs no config, so any argv reaches it.
        let key = LegacyRegistryKey::from_argv(value.to_string());

        let mut miss = Config::new();
        let refusal = remove_project(&mut miss, &key)
            .expect_err("removing from an empty registry must refuse");
        out.push(("remove (miss)".to_string(), refusal.to_string()));

        let mut hit = config_holding(value);
        remove_project(&mut hit, &key).expect(
            "D-17-3: a legacy key an older build registered must still remove on \
             its RAW bytes",
        );
        assert!(
            !hit.projects.contains_key(value),
            "the hit path must actually remove the key, or the echo below is \
             about a removal that did not happen"
        );
        // The `Removed project '…'` echo the `Remove` arm prints on success.
        out.push((
            "remove (hit) echo".to_string(),
            key.escaped_for_display().to_string(),
        ));

        // The two functions that build the carrier themselves: this control bounds their message
        // half.
        let mut absent = Config::new();
        out.push((
            "record_opt_in (miss)".to_string(),
            record_opt_in(&mut absent, value)
                .expect_err("an absent alias must refuse")
                .to_string(),
        ));
        out.push((
            "clear_opt_in (miss)".to_string(),
            clear_opt_in(&mut absent, value)
                .expect_err("an absent alias must refuse")
                .to_string(),
        ));

        out
    }

    /// Alias error messages and `remove` output carry neither invisible-formatting nor control
    /// characters; neither class subsumes the other (`ESC` is `Cc`).
    #[test]
    fn a_refusal_never_carries_a_raw_control_or_invisible_character() {
        use crate::test_support::LOOK_ALIKE_PAIRS;
        use crate::text::{is_invisible_formatting_char, render_for_terminal};

        // Imported, never respelled, plus two local witnesses for what `LOOK_ALIKE_PAIRS` lacks, as
        // `\u{...}` escapes because no raw control character appears in the source.
        let corpus: Vec<(String, String)> = LOOK_ALIKE_PAIRS
            .iter()
            .map(|(clean, hostile)| ((*clean).to_string(), (*hostile).to_string()))
            .chain([
                // ESC, the ANSI/OSC introducer: printed raw it is a live color sequence from a row
                // on disk.
                ("ev[31mil".to_string(), "ev\u{1b}[31mil".to_string()),
                // C1: `U+009B` is the single-character CSI, equal to `ESC [`, so stripping `ESC`
                // alone leaves the capability.
                ("a31mb".to_string(), "a\u{9b}31mb".to_string()),
            ])
            .collect();

        // NON-VACUITY, per class: an implication over a corpus that cannot fail is vacuously true.
        let invisible_witnesses = corpus
            .iter()
            .filter(|(_, hostile)| hostile.chars().any(is_invisible_formatting_char))
            .count();
        let control_witnesses = corpus
            .iter()
            .filter(|(_, hostile)| hostile.chars().any(is_terminal_control_char))
            .count();
        assert!(
            invisible_witnesses > 0,
            "no corpus member carries an invisible-formatting character, so \
             assertion 3's first half is about a corpus that could not fail"
        );
        assert!(
            control_witnesses > 0,
            "no corpus member carries a terminal-control character, so assertion \
             3's second half is about a corpus that could not fail. The `ESC` \
             and C1 witnesses are what put that class in reach — WR-01 is \
             precisely the finding that one class had been answered and the \
             other had not"
        );
        for (_, hostile) in &corpus {
            assert_ne!(
                render_for_terminal(hostile).to_string(),
                *hostile,
                "{hostile:?} passes through `render_for_terminal` unchanged, so \
                 it is not a hostile fixture at all"
            );
        }

        let mut subjects_seen = 0_usize;
        for (clean, hostile) in &corpus {
            // ARRIVAL before the property, so a subject that does not name the value fails HERE
            // instead of passing by silence.
            for (subject, message) in messages_for(clean) {
                assert!(
                    message.contains(clean),
                    "{subject} does not name the clean value {clean:?} at all: \
                     {message:?}. A refusal that drops the value it refused is \
                     not actionable, and it would pass the absence assertions \
                     below by silence"
                );
            }

            // THE PROPERTY, both classes.
            for (subject, message) in messages_for(hostile) {
                subjects_seen += 1;
                let invisible: Vec<char> = message
                    .chars()
                    .filter(|c| is_invisible_formatting_char(*c))
                    .collect();
                assert!(
                    invisible.is_empty(),
                    "{subject} carried {invisible:?} from {hostile:?} into its \
                     own message. Those characters render as nothing, so what \
                     the operator reads is not what the value is — Trojan \
                     Source (CVE-2021-42574) in a refusal. Message: {message:?}"
                );
                let controls: Vec<char> = message
                    .chars()
                    .filter(|c| is_terminal_control_char(*c))
                    .collect();
                assert!(
                    controls.is_empty(),
                    "{subject} carried {controls:?} from {hostile:?} into its \
                     own message. `ESC`, C0, `DEL` and C1 are how text read off \
                     disk repaints the screen, forges a status line or sets the \
                     window title. `Cf` union `Default_Ignorable` does NOT \
                     contain them, so escaping only the invisible class leaves \
                     this open (WR-01). Message: {message:?}"
                );
            }
        }

        assert!(
            subjects_seen == corpus.len() * 4,
            "only {subjects_seen} subject/value pairs were checked across \
             {} corpus members. Each member must reach all four subjects — \
             both halves of `remove`, and the two opt-in functions — or a \
             subject has silently dropped out of the list this control checks",
            corpus.len()
        );
    }

    /// Two aliases that render identically cannot both name a project: the constructor refuses the
    /// second.
    #[test]
    fn registering_a_look_alike_beside_its_visible_twin_is_refused() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        let mut config = empty_config();

        add_project(&mut config, &visible("demo"), dir.path()).expect("the visible twin registers");

        let refused = Alias::new("demo\u{200b}").expect_err(
            "an alias that renders exactly like `demo` must not be constructible, or a \
             second project can exist that no reader can tell from the first",
        );
        assert!(
            matches!(refused, AliasRefusal::InvisibleFormatting { .. }),
            "the refusal must name the look-alike harm rather than borrowing a \
             blankness message: got {refused:?}"
        );
        assert_eq!(
            config.projects.len(),
            1,
            "exactly one project may exist for a name that renders one way"
        );

        // Every look-alike member, and every wholly-blank shape, refused
        // through the ONE constructor — no hand-picked subset.
        for (visible_member, look_alike) in crate::test_support::LOOK_ALIKE_PAIRS {
            assert!(
                Alias::new(visible_member).is_ok(),
                "{visible_member:?} must remain registrable — the refusal is \
                 about the invisible bytes, not about the pair"
            );
            assert!(
                Alias::new(look_alike).is_err(),
                "{look_alike:?} renders exactly as {visible_member:?} and must \
                 not become a registry key"
            );
        }
        for blank in crate::test_support::DEGENERATE {
            assert!(
                Alias::new(blank).is_err(),
                "{blank:?} carries no visible name and must not become a \
                 registry key"
            );
        }

        // The accepting direction, so the constructor is not a predicate that
        // refuses everything.
        for legitimate in ["demo", "myproj-2", "a.b"] {
            assert!(
                Alias::new(legitimate).is_ok(),
                "{legitimate:?} is a shape the tool registers and must keep \
                 being registrable"
            );
        }
    }

    /// Outside `[A-Za-z0-9._-]` is refused for not being in the alphabet, as a deny-list can always
    /// be one code point short. The Cyrillic case carries nothing invisible, and
    /// `carries_invisible_formatting` is no homoglyph defense.
    #[test]
    fn an_alias_outside_the_identity_alphabet_is_refused_with_the_product_trade() {
        for outside in [
            "\u{434}\u{435}\u{43c}\u{43e}", // Cyrillic
            "demo\u{202e}",                 // bidi override
            "demo\u{e0041}",                // tag character
            "d\u{e9}mo",                    // Latin-1 accented — visible, and still not an identity
            "\u{65e5}\u{672c}",             // CJK
        ] {
            let refused = Alias::new(outside)
                .expect_err("a value outside the identity alphabet is not an alias");
            assert!(
                matches!(
                    refused,
                    AliasRefusal::OutsideIdentityAlphabet { .. }
                        | AliasRefusal::InvisibleFormatting { .. }
                ),
                "{outside:?} must be refused by the alphabet (or by the earlier, \
                 more specific invisible-formatting clause), not by a generic \
                 path-component message: got {refused:?}"
            );
        }

        // This refusal is a CHOSEN narrowing, not a never-legitimate value, so the message owes the
        // trade-off and the way out.
        let refused = Alias::new("\u{434}\u{435}\u{43c}\u{43e}").unwrap_err();
        let message = refused.to_string();
        for owed in ["A-Z a-z 0-9 . _ -", "may be named anything", "remove"] {
            assert!(
                message.contains(owed),
                "the refusal message must carry {owed:?} — it reports a trade \
                 this build chose, so it owes the user the rule, the fact that \
                 the FOLDER is unrestricted, and the recovery route. Got: \
                 {message}"
            );
        }

        // The accepting direction, so the alphabet is not a predicate that
        // refuses everything.
        for legitimate in ["demo", "myproj-2", "a.b", "A_1", "20", "RID"] {
            assert!(
                Alias::new(legitimate).is_ok(),
                "{legitimate:?} is drawn entirely from the alphabet and must \
                 remain registrable"
            );
        }
    }

    /// An all-non-ASCII folder name must not derive a run of separators (`"-"`, which
    /// [`unique_alias`] grows into `"-2"`) or `""`. Here because `derive_alias` is private.
    #[test]
    fn a_folder_named_in_a_non_latin_script_derives_a_usable_alias_or_refuses_with_the_hint() {
        for folder in [
            "\u{43f}\u{440}\u{43e}\u{435}\u{43a}\u{442}", // проект
            "\u{65e5}\u{672c}\u{8a9e}",                   // 日本語
            "\u{645}\u{634}\u{631}\u{648}\u{639}",        // مشروع
        ] {
            let derived = derive_alias(Path::new("/tmp").join(folder).as_path());

            assert!(
                !derived.is_empty() && derived != "-" && derived.chars().any(|c| c != '-'),
                "a folder named {folder:?} must not derive the empty string, \
                 {:?}, or an all-separator run — `unique_alias` would then queue \
                 every such folder under one meaningless prefix. Got: {derived:?}",
                "-"
            );

            let usable = derived.chars().all(crate::text::is_identity_char)
                && derived.chars().any(|c| c.is_ascii_alphanumeric());
            if usable {
                assert!(
                    Alias::new(&derived).is_ok(),
                    "a derived value inside the alphabet must construct: \
                     {derived:?}"
                );
            } else {
                let refused = Alias::new(&derived).expect_err(
                    "if the sanitizer did not produce a usable alias, the \
                     downstream judgment must refuse it rather than admit a key \
                     the envelope seam would reject",
                );
                assert!(
                    refused
                        .to_string()
                        .contains("Register it under an ASCII alias"),
                    "and the refusal must name the explicit-alias route: \
                     {refused}"
                );
            }
        }

        // The ASCII path, including the separator mapping: a space must not survive and be refused
        // as `Whitespace` downstream.
        assert_eq!(derive_alias(Path::new("/tmp/MyApp")), "myapp");
        assert_eq!(derive_alias(Path::new("/tmp/my app")), "my-app");
    }

    /// An `Alias` can always name its own envelope root.
    #[test]
    fn every_constructible_alias_can_name_its_own_envelope_root() {
        for legitimate in ["demo", "myproj-2", "a.b", "20", "RID"] {
            let alias = Alias::new(legitimate).expect("a registrable alias");
            assert!(
                crate::envelope::envelope_dir_in(Path::new("/data/envelope"), alias.as_str())
                    .is_some(),
                "{legitimate:?} registers, so it must be able to name its \
                 envelope root — registration must never be looser than the seam"
            );
        }
    }

    #[test]
    fn auto_register_adds_new_gsd_project() {
        let dir = tempdir().unwrap();
        make_gsd_project(dir.path());
        let mut config = empty_config();
        let sessions = vec![make_session(dir.path().to_path_buf())];

        let added = discover(&mut config, &sessions);

        assert_eq!(added.len(), 1);
        assert_eq!(config.projects.len(), 1);
        let alias = &added[0].0;
        assert!(config.projects.contains_key(alias));
    }

    #[test]
    fn auto_register_skips_existing_canonical_path() {
        let dir = tempdir().unwrap();
        make_gsd_project(dir.path());
        let canonical = dir.path().canonicalize().unwrap();
        let mut config = empty_config();
        add_project(&mut config, &visible("existing"), &canonical).unwrap();
        let sessions = vec![make_session(canonical.clone())];

        let added = discover(&mut config, &sessions);

        assert!(added.is_empty());
        assert_eq!(config.projects.len(), 1);
    }

    #[test]
    fn auto_register_skips_non_gsd_project() {
        let dir = tempdir().unwrap();
        // Intentionally NO .planning/ directory
        let mut config = empty_config();
        let sessions = vec![make_session(dir.path().to_path_buf())];

        let added = discover(&mut config, &sessions);

        assert!(added.is_empty());
        assert!(config.projects.is_empty());
    }

    #[test]
    fn auto_register_dedupes_within_single_pass() {
        let dir = tempdir().unwrap();
        make_gsd_project(dir.path());
        let mut config = empty_config();
        let sessions = vec![
            make_session(dir.path().to_path_buf()),
            make_session(dir.path().to_path_buf()),
        ];

        let added = discover(&mut config, &sessions);

        assert_eq!(added.len(), 1);
        assert_eq!(config.projects.len(), 1);
    }

    #[test]
    fn auto_register_uses_suffix_on_alias_collision() {
        // Two different directories sharing the same basename.
        let parent_a = tempdir().unwrap();
        let parent_b = tempdir().unwrap();
        let path_a = parent_a.path().join("myproj");
        let path_b = parent_b.path().join("myproj");
        make_gsd_project(&path_a);
        make_gsd_project(&path_b);

        let mut config = empty_config();
        // Pre-register the first one under its natural alias.
        add_project(
            &mut config,
            &visible("myproj"),
            &path_a.canonicalize().unwrap(),
        )
        .unwrap();

        let sessions = vec![make_session(path_b)];
        let added = discover(&mut config, &sessions);

        assert_eq!(added.len(), 1);
        assert_eq!(added[0].0, "myproj-2");
        assert!(config.projects.contains_key("myproj"));
        assert!(config.projects.contains_key("myproj-2"));
    }

    #[test]
    fn record_opt_in_stamps_a_record_with_a_second_precision_timestamp() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        std::fs::write(dir.path().join("CLAUDE.md"), "# Project\n").unwrap();
        let mut config = empty_config();
        add_project(&mut config, &visible("opted"), dir.path()).unwrap();

        assert!(
            !is_opted_in(&config, "opted"),
            "registration alone never opts a project in (D-14)"
        );

        record_opt_in(&mut config, "opted").unwrap();

        let record = config.projects["opted"]
            .driver_opt_in
            .as_ref()
            .expect("record_opt_in constructs the record");

        // Second precision, RFC3339, `Z`, so an opt-in stamp and a run's `ended_at` compare without
        // normalizing.
        assert!(
            record.opted_in_at.ends_with('Z'),
            "the stamp is UTC with a Z suffix, got: {}",
            record.opted_in_at
        );
        assert!(
            !record.opted_in_at.contains('.'),
            "second precision means no fractional part, got: {}",
            record.opted_in_at
        );
        assert_eq!(
            record.opted_in_at.len(),
            20,
            "`YYYY-MM-DDTHH:MM:SSZ` is 20 characters, got: {}",
            record.opted_in_at
        );

        // `claude_md_digest` is not written; the digest lives in `prompt_inputs` as SHA-256, since
        // FNV-1a is documented as no security control.
        assert_eq!(
            record.claude_md_digest, None,
            "this build must not write the legacy key; it is kept on the struct \
             only so an older binary's load-and-save stays non-destructive"
        );

        let claude_md = record
            .prompt_inputs
            .iter()
            .find(|entry| entry.path == "CLAUDE.md")
            .expect("`CLAUDE.md` is one of the disclosed prompt inputs");
        let digest = claude_md
            .digest
            .as_ref()
            .expect("a project that has a CLAUDE.md records its digest");
        assert!(
            digest.starts_with("sha256:"),
            "the re-confirmation digest must be collision resistant, got: {digest}"
        );

        // The whole disclosed set is recorded, not just the files that exist —
        // an absent file is `None`, so its later appearance is drift.
        assert_eq!(
            record.prompt_inputs.len(),
            DISCLOSED_PROMPT_INPUTS.len(),
            "every disclosed file gets an entry, present or not"
        );

        assert!(is_opted_in(&config, "opted"));
    }

    #[test]
    fn clear_opt_in_removes_the_record_entirely() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        let mut config = empty_config();
        add_project(&mut config, &visible("opted"), dir.path()).unwrap();
        record_opt_in(&mut config, "opted").unwrap();

        clear_opt_in(&mut config, "opted").unwrap();

        assert!(
            config.projects["opted"].driver_opt_in.is_none(),
            "withdrawal removes the record; there is no second representation of 'no'"
        );
        assert!(!is_opted_in(&config, "opted"));
        assert!(
            config.projects.contains_key("opted"),
            "withdrawing the opt-in never unregisters the project"
        );
    }

    #[test]
    fn auto_registration_leaves_every_discovered_project_not_opted_in() {
        let dir_a = tempdir().unwrap();
        let dir_b = tempdir().unwrap();
        make_gsd_project(dir_a.path());
        make_gsd_project(dir_b.path());
        // A CLAUDE.md present at discovery time must make no difference at all.
        std::fs::write(dir_a.path().join("CLAUDE.md"), "# A\n").unwrap();

        let mut config = empty_config();
        let sessions = vec![
            make_session(dir_a.path().to_path_buf()),
            make_session(dir_b.path().to_path_buf()),
        ];

        let added = discover(&mut config, &sessions);

        assert_eq!(added.len(), 2, "both discovered projects register");
        for (alias, entry) in &config.projects {
            assert!(
                entry.driver_opt_in.is_none(),
                "discovery may REGISTER; driving requires a separate, explicit, \
                 persisted opt-in — but '{alias}' came back opted in (D-15)"
            );
        }
    }

    #[test]
    fn auto_register_returns_canonical_paths() {
        let dir = tempdir().unwrap();
        make_gsd_project(dir.path());
        let mut config = empty_config();
        let sessions = vec![make_session(dir.path().to_path_buf())];

        let added = discover(&mut config, &sessions);

        let canonical = dir.path().canonicalize().unwrap();
        assert_eq!(added[0].1, canonical);
    }

    fn family_entry(root: &Path) -> crate::config::PromptInput {
        current_prompt_inputs(root)
            .into_iter()
            .find(|entry| entry.path == KEYED_HANDOFF_FAMILY)
            .expect("the keyed handoff family is a disclosed entry")
    }

    fn planning_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".planning")).unwrap();
        for (name, body) in files {
            std::fs::write(dir.path().join(".planning").join(name), body).unwrap();
        }
        dir
    }

    #[test]
    fn the_keyed_family_is_one_templated_entry_with_no_digest_when_absent() {
        let dir = planning_with(&[]);
        let inputs = current_prompt_inputs(dir.path());
        assert_eq!(inputs.len(), DISCLOSED_PROMPT_INPUTS.len());
        assert_eq!(DISCLOSED_PROMPT_INPUTS.len(), 6);
        let entry = family_entry(dir.path());
        assert_eq!(entry.path, ".planning/HANDOFF.<key>.json");
        assert_eq!(entry.digest, None);
    }

    #[test]
    fn the_family_digest_moves_with_exactly_the_members_the_reader_reads() {
        let dir = planning_with(&[("HANDOFF.s1.json", r#"{"next_action":"a"}"#)]);
        let planning = dir.path().join(".planning");
        let digest = |dir: &tempfile::TempDir| family_entry(dir.path()).digest;
        let first = digest(&dir).expect("a member gives a digest");
        assert!(first.starts_with("sha256:"));

        // Changing a member's bytes moves it.
        std::fs::write(planning.join("HANDOFF.s1.json"), r#"{"next_action":"b"}"#).unwrap();
        let changed = digest(&dir).unwrap();
        assert_ne!(changed, first);

        // Another keyed member moves it.
        std::fs::write(planning.join("HANDOFF.latest.reviewer.json"), "{}").unwrap();
        let two = digest(&dir).unwrap();
        assert_ne!(two, changed);

        // A non-grammar name and the legacy file (its own entry) do not.
        std::fs::write(planning.join("HANDOFF.s1.json.bak"), "x").unwrap();
        std::fs::write(planning.join("HANDOFF.json"), "{}").unwrap();
        assert_eq!(digest(&dir).unwrap(), two);

        // A member the reader refuses still counts by appearing.
        std::fs::create_dir(planning.join("HANDOFF.s2.json")).unwrap();
        let refused = digest(&dir).unwrap();
        assert_ne!(refused, two);

        // A member vanishing moves it back.
        std::fs::remove_dir(planning.join("HANDOFF.s2.json")).unwrap();
        assert_eq!(digest(&dir).unwrap(), two);
    }

    #[test]
    fn the_family_digest_stops_at_the_readers_64_name_bound() {
        let dir = planning_with(&[]);
        let planning = dir.path().join(".planning");
        for i in 0..64 {
            std::fs::write(planning.join(format!("HANDOFF.m{i:02}.json")), "{}").unwrap();
        }
        let base = family_entry(dir.path()).digest.unwrap();
        // A 65th name that sorts after the 64 is never read: nothing moves.
        std::fs::write(planning.join("HANDOFF.z.json"), "{}").unwrap();
        assert_eq!(family_entry(dir.path()).digest.unwrap(), base);
        // One that sorts before them displaces the last: the digest moves.
        std::fs::write(planning.join("HANDOFF.a.json"), "{}").unwrap();
        assert_ne!(family_entry(dir.path()).digest.unwrap(), base);
    }

    #[test]
    fn a_keyed_handoff_appearing_after_opt_in_is_drift() {
        let dir = planning_with(&[]);
        std::fs::write(dir.path().join("CLAUDE.md"), "# Project\n").unwrap();
        let mut config = empty_config();
        add_project(&mut config, &visible("opted"), dir.path()).unwrap();
        record_opt_in(&mut config, "opted").unwrap();
        let record = config.projects["opted"]
            .driver_opt_in
            .clone()
            .expect("opted in");
        assert_eq!(check_prompt_input_drift(dir.path(), &record), None);

        std::fs::write(
            dir.path().join(".planning/HANDOFF.s1.json"),
            r#"{"next_action":"x"}"#,
        )
        .unwrap();
        assert_eq!(
            check_prompt_input_drift(dir.path(), &record),
            Some(OptInDrift::Changed {
                path: ".planning/HANDOFF.<key>.json".to_string()
            })
        );
    }
}
