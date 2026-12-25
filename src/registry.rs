use crate::config::{Config, DriverOptIn, PromptInput, RegisteredProject};
use crate::session_detector::ClaudeSession;
use anyhow::{bail, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// A string that has been judged fit to be a registry key.
///
/// **Registration is closed at the ENTRY, not at the seam** (D-17-2). Before
/// this type existed, `add_project` carried its own `is_empty` +
/// `contains(char::is_whitespace)` pair — one more spelling of "is this a
/// name?", beside `text::carries_visible_content` and
/// `journal::is_plain_path_component`. Pass 6 measured what that cost:
/// `add_project("demo")` and `add_project("demo\u{200b}")`
/// both returned `Ok`, so two aliases that render identically named two
/// different projects, two opt-ins and two envelope roots.
///
/// The private field plus a single fallible constructor makes an unjudged alias
/// **unrepresentable** at the registration functions' signatures. The
/// constructor judges nothing itself: every clause delegates, so there is no
/// spelling of its own left to drift.
///
/// **The invariant, in one sentence: an `Alias` always satisfies
/// [`crate::journal::is_plain_path_component`]**, so every alias this build
/// admits into `config.json` can name its own envelope root. The final clause
/// is what carries that invariant; the clauses above it exist to give the
/// likely refusals their own honest message. As of D-19-2 the set is also
/// bounded from the other direction — an `Alias` is drawn entirely from
/// [`crate::text::is_identity_char`]'s finite alphabet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias(String);

/// Why a candidate alias is not one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AliasRefusal {
    /// Nothing in it can be seen.
    NotVisible,
    /// It carries a character that renders as nothing, so it is
    /// indistinguishable on screen from an alias that does not.
    InvisibleFormatting {
        /// The candidate, verbatim.
        alias: String,
    },
    /// It carries whitespace.
    Whitespace,
    /// It carries a character outside the identity alphabet `[A-Za-z0-9._-]`.
    ///
    /// **The only refusal in this enum that owes the user a product decision
    /// rather than a defect report** (D-19-2). The others describe values that
    /// were never legitimate; this one describes a value that an older build
    /// accepted and this one will not, so its message carries the trade and the
    /// route rather than only the rule.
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

/// **The ONE producer, so no consumer has to be named** (D-21-3, CR-01).
///
/// Every variant that embeds the refused candidate routes it through
/// [`crate::text::display_identity`] first. That closes `src/main.rs:91` and
/// `src/main.rs:359` — and every refusal echo added after this one — without
/// this file, or that one, naming any of them. One producer beats three
/// consumers, and beats a list of three consumers that will be four next round.
///
/// # The measurement that made this different from what the plan predicted
///
/// The plan expected these echoes to be emitting RAW invisible bytes. Measured
/// with a scratch program against this toolchain, they were not:
///
/// ```text
/// U+202E Cf                                  -> "demo\u{202e}"   survivors: []
/// U+00AD Cf                                  -> "demo\u{ad}"     survivors: []
/// U+E0041 Cf (tag)                           -> "demo\u{e0041}"  survivors: []
/// U+180E Cf                                  -> "demo\u{180e}"   survivors: []
/// U+FE0F Mn + Default_Ignorable              -> "demo\u{fe0f}"   survivors: []
/// U+034F Mn + Default_Ignorable              -> "demo\u{34f}"    survivors: []
/// U+E0100 Mn + Default_Ignorable (VS17)      -> "demo\u{e0100}"  survivors: []
/// ```
///
/// `{alias:?}` — `str`'s `Debug` — already escaped every member of the class it
/// was handed. So the harm here was never "an invisible character reaches the
/// terminal through a refusal". It was subtler and is worth naming, because it
/// is this phase's own recurring shape one level down: **the guarantee rested on
/// `core::char::is_printable`, a standard-library table that no test in this
/// tree pins, no doc in this tree names, that can move with a toolchain
/// upgrade, and that is a SECOND spelling of a class this project already
/// derives for itself in [`crate::text`].** Two spellings of one judgment is
/// exactly the defect D-19-2 removed from `Alias::new`.
///
/// Escaping here replaces that accident with the project's own derived class, in
/// the project's own notation (`U+202E`, not `\u{202e}`), and `{:?}` then adds
/// nothing because the escaped form is ASCII. What a reader gets is one
/// notation, produced by one predicate, certified by one test.
impl std::fmt::Display for AliasRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Bound once, above the match, so a variant added tomorrow cannot embed
        // the candidate without going through it.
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

/// A registry key an OLDER build accepted, on its way to being removed.
///
/// **This type judges NOTHING, and that is its entire content** (D-17-3). It
/// must accept exactly what an older build registered — invisible bytes,
/// look-alike scripts, anything — because removal is the documented recovery
/// route for precisely those entries and a removal that could not name them
/// would make a bad entry permanent. [`Alias`] is the type for a value being
/// CREATED; this is the type for a value being LOOKED UP and thrown away.
///
/// **What it buys is that ACCEPTING and ECHOING become two different questions
/// the compiler asks separately** (21-21, T-21-21-03). Before it, the `Remove`
/// arm bound a bare `String` and `println!("Removed project '{}'", alias)`
/// compiled without anyone deciding anything; a bidi spoof through that line was
/// measured by verification pass 8. The type has:
///
/// * **no `Display`** — so it cannot be interpolated at all,
/// * **no `Into<Cow<str>>`, no `Deref`, no `AsRef<str>`** — so it cannot be
///   coerced into one either,
/// * exactly two accessors, each named after the question it answers:
///   [`as_raw_for_lookup_only`](Self::as_raw_for_lookup_only) and
///   [`escaped_for_display`](Self::escaped_for_display).
///
/// The raw accessor is deliberately unattractive to type. Reaching for it is a
/// choice a reviewer can see in a diff, which is what a bare `String` never was.
///
/// # CORRECTION, 2026-08-27 (`21-23`, WR-04) — `{:?}` is a route the claim above does not close
///
/// **The sentence this corrects, quoted verbatim from the list above:**
///
/// > * **no `Display`** — so it cannot be interpolated at all,
///
/// That is true of [`std::fmt::Display`] and **false as written**, because
/// `#[derive(Debug)]` sits immediately below it. `{key:?}` interpolates, and the
/// derived `Debug` prints the RAW bytes — so a bidi override or a tag character
/// in a legacy key reaches any log line, panic message, `anyhow` chain or
/// derived `Debug` of a containing struct, which is the same Trojan Source route
/// the `Display` absence was written to close. "Cannot be interpolated at all"
/// should read "cannot be interpolated through `Display`".
///
/// **Two further things this type claimed that it could not certify, both now
/// fixed elsewhere rather than here.** Its absent-trait list had no control that
/// could go red — the only evidence was a compile error quoted in a comment at
/// `src/main.rs`, and a comment cannot fail. [`crate::text::Untrusted`] is the
/// general form of this shape, and
/// `text::tests::an_untrusted_carrier_implements_none_of_the_string_conversions`
/// asserts the three absences at RUNTIME, in both directions, observed red by
/// planting the impls.
///
/// **The derive is deliberately NOT removed in this commit.** Removing it
/// belongs with the promote — plan `21-24` demotes this type onto
/// [`crate::text::Untrusted`], whose `Debug` is hand-written and prints the
/// escaped form, and its two purpose-named accessors delegate. One change per
/// commit, each with its own control: this commit corrects the CLAIM, `21-24`'s
/// closes the ROUTE.
///
/// # CORRECTION, 2026-08-27 (`21-24`) — the route is closed and the promote has landed
///
/// **The sentence this corrects, quoted verbatim from the paragraph
/// immediately above:**
///
/// > **The derive is deliberately NOT removed in this commit.**
///
/// It is removed in `21-24`'s. `#[derive(Debug)]` is gone, and the inner value
/// is now a [`crate::text::Untrusted`] rather than a `String`, so `{key:?}` no
/// longer resolves at all — and if a `Debug` were ever derived again it would
/// print the CARRIER's hand-written impl, which is
/// [`shown`](crate::text::Untrusted::shown). Measured before it was removed:
/// `grep -rn "LegacyRegistryKey" src/ tests/` names 14 lines, of which the only
/// non-doc ones are this definition, `from_argv` at `src/main.rs:158` and
/// `remove_project`'s signature. **There was no `{:?}` consumer anywhere in
/// `src/` or `tests/`**, so the cheapest correct answer is to let the field
/// carry the property rather than to restate it in a hand-written impl.
///
/// **The trait list above is likewise no longer this doc's claim to make.** The
/// withheld conversions — no `Display`, no `AsRef<str>`, no `Deref`, no
/// `Borrow<str>`, no `Into<Cow<'_, str>>`, no `serde` — belong to
/// [`crate::text::Untrusted`], the general carrier this type is now the
/// argv-lookup variant of, and they are certified by
/// `text::tests::an_untrusted_carrier_implements_none_of_the_string_conversions`
/// — a runtime control observed RED by planting the impls. A doc comment cannot
/// fail; that control can. This type inherits the certificate through the
/// wrapper rather than asserting anything of its own.
///
/// **Why the type survives the promote rather than being deleted.** Its two
/// accessor names carry the D-17-3 argument at the call sites in `main.rs`, and
/// `as_raw_for_lookup_only` says something `as_raw_for_logic_only` does not:
/// that this particular raw use is a REGISTRY LOOKUP, keyed by exactly these
/// bytes. Deleting it would cost the reader that (D-21-16).
pub struct LegacyRegistryKey(crate::text::Untrusted);

impl LegacyRegistryKey {
    /// Wrap an argv string. **No judgment is applied and none may be added** —
    /// see the type's own doc for why (D-17-3).
    pub fn from_argv(raw: String) -> Self {
        Self(crate::text::Untrusted::from_untrusted_source(raw))
    }

    /// The raw bytes, for the membership check and the removal ONLY.
    ///
    /// `config.projects` is keyed by exactly these bytes. An escaped key would
    /// miss every legacy entry, which is the regression this accessor's name
    /// exists to make visible at the call site.
    ///
    /// Delegates to [`crate::text::Untrusted::as_raw_for_logic_only`]. The name
    /// differs on purpose: the general accessor says *not for display*, this
    /// one says *and the reason is that a registry is keyed by these bytes*.
    pub fn as_raw_for_lookup_only(&self) -> &str {
        self.0.as_raw_for_logic_only()
    }

    /// The form a human READS.
    ///
    /// **Both classes, since `21-24` (WR-01).** This used to be
    /// [`crate::text::display_identity`] alone, which answers only the
    /// invisible-formatting half — `Cf` ∪ `Default_Ignorable`. `ESC` is `Cc`
    /// and in neither, so a legacy key carrying `\u{1b}[31m` printed a live
    /// ANSI colour sequence through `Removed project '…'`; measured at the
    /// built binary before this change. It now delegates to
    /// [`crate::text::Untrusted::shown`], which is
    /// [`crate::text::render_for_terminal`] — the ONE composition of the
    /// control class and the invisible-formatting class, so this call site does
    /// not get to decide that question for itself.
    pub fn escaped_for_display(&self) -> crate::text::Rendered {
        self.0.shown()
    }

    /// The carrier itself, for handing to a producer that escapes.
    ///
    /// Exists for exactly one caller — [`project_not_found`] — and that is the
    /// point: the not-found sentence has ONE producer, and the producer takes
    /// the carrier rather than a string, so no call site can reach it with a
    /// value it escaped (or forgot to escape) itself.
    pub fn as_untrusted(&self) -> &crate::text::Untrusted {
        &self.0
    }
}

/// **The ONE producer of the "project not found" sentence** (D-21-15, CR-01).
///
/// One producer beats three consumers, and beats a list of three consumers that
/// will be four next round — the argument `impl Display for AliasRefusal` above
/// makes, applied to the other sentence this module spells more than once.
/// Before this, [`record_opt_in`], [`clear_opt_in`] and [`remove_project`] each
/// wrote `bail!("Project not found: {}", alias)`, and round 8's escape landed on
/// none of them.
///
/// **It takes the carrier, not a `&str`, and that is the mechanism rather than a
/// style choice.** A `&str` parameter would let a caller hand it a value it had
/// already mangled, or a value it should have escaped and did not; taking
/// [`crate::text::Untrusted`] means the only way to reach this function is to
/// have the raw bytes in a type that cannot be interpolated, so the escape
/// happens here and only here.
pub fn project_not_found(key: &crate::text::Untrusted) -> anyhow::Error {
    anyhow::anyhow!("Project not found: {}", key.shown())
}

impl Alias {
    /// Judge a candidate alias, delegating every clause.
    ///
    /// **This function judges nothing itself, on purpose.** Four independent
    /// spellings of "is this a name?" is how `add_project` came to accept a
    /// value the envelope seam refuses. The order is chosen so the most
    /// specific true statement is the one the user reads.
    pub fn new(raw: &str) -> Result<Self, AliasRefusal> {
        // 1. Emptiness, by the one production spelling of it.
        if !crate::text::carries_visible_content(raw) {
            return Err(AliasRefusal::NotVisible);
        }
        // 2. Identity — a DIFFERENT question from 1, and the one that lost.
        //    `"demo\u{200b}"` passes clause 1 by construction.
        if crate::text::carries_invisible_formatting(raw) {
            return Err(AliasRefusal::InvisibleFormatting {
                alias: raw.to_string(),
            });
        }
        // 3. The one rule kept from the deleted predicate, and it is kept
        //    because it is STRICTER than the path-component question below:
        //    `"my app"` is a perfectly good directory name and a bad alias to
        //    type at a shell. This is a usability rule, not a blankness
        //    judgment — clause 1 is the blankness judgment.
        if raw.contains(char::is_whitespace) {
            return Err(AliasRefusal::Whitespace);
        }
        // 4. The identity ALPHABET — the finite direction (D-19-2). It sits
        //    above the path-component clause so a non-ASCII alias reads the
        //    message that carries the product trade and the recovery route,
        //    rather than "not a single plain directory name", which would be
        //    true and unhelpful. Like every other clause here it judges nothing
        //    itself: `text::is_identity_char` is the one spelling.
        if !raw.chars().all(crate::text::is_identity_char) {
            return Err(AliasRefusal::OutsideIdentityAlphabet {
                alias: raw.to_string(),
            });
        }
        // 5. The clause that carries the invariant: separators, `..`,
        //    traversal tokens, embedded control characters. An alias that
        //    cannot name an envelope root must not become a registry key —
        //    that mismatch is WR-06's falsehood generator.
        if !crate::journal::is_plain_path_component(raw) {
            return Err(AliasRefusal::NotPlainComponent {
                alias: raw.to_string(),
            });
        }
        Ok(Self(raw.to_string()))
    }

    /// The judged alias.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// `impl Display for Alias` is WITHDRAWN (D-21-2, CR-01).
//
// **What the withdrawal buys, and it is not the four sites it named.** With the
// impl in place, `format!("{alias}")` compiles anywhere and renders the raw
// bytes, so every render site is a site somebody has to REMEMBER. Without it,
// the compiler names every interpolation and each one has to be resolved
// deliberately: `as_str()` where the value is a lookup, a comparison, a path
// segment or a tracing field, and `crate::text::display_identity` where a human
// reads it. The point is not the four sites that existed — it is that the fifth,
// added tomorrow, is a compile error rather than a bug nobody sees.
//
// The reach is small and saying so is the point: it does NOT catch
// `Removed project '{}'` in `main.rs`, whose arm binds a raw argv `String` and
// never an `Alias` (that is `LegacyRegistryKey`'s job), and it does not catch
// the TUI, where no identity type reaches at all (that is the `Screen` census's
// job). Three mechanisms, three measured reaches, none doing another's work.

/// A registration refused because the path is a git LINKED worktree.
///
/// **Why a linked worktree is never a project root** (quick 260925-x0v): a
/// linked worktree shares its main repository's history — including the
/// checked-out `.planning/` — so registering it duplicates a project that is
/// already (or should be) registered under its main worktree. For GSD executor
/// worktrees at `<repo>/.claude/worktrees/agent-*` it is worse: the directory
/// is deleted when the agent finishes, leaving a registry entry pointing at
/// nothing.
///
/// Typed rather than a bare `bail!` so the CLI can `downcast_ref` it and name
/// the main worktree to add instead. Hand-written `Display` + empty
/// `std::error::Error`, per the `src/error.rs` convention (no `thiserror`).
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

/// The most bytes read from a gitfile or a `commondir` file. Both are one line
/// in practice; the cap is what keeps a hostile multi-gigabyte file from
/// stalling the session poll (T-x0v-01).
const GITFILE_READ_CAP: u64 = 4096;

/// Read at most [`GITFILE_READ_CAP`] bytes of a REGULAR file.
///
/// Anything that is not a regular file (FIFO, socket, device) is never opened:
/// opening a FIFO blocks until a writer appears, which would freeze the TUI.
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

/// Fold `.` and `..` components lexically, for a path that may no longer exist
/// (an admin dir already removed by `git worktree prune`, a deleted worktree).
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

/// The main worktree of the repository whose common git dir is `common_dir`.
///
/// `<main>/.git` -> `<main>`. Anything else — a bare repository, whose common
/// dir IS the repository — is returned as-is [inferred: a bare repository has
/// no main worktree, so the refusal names the repository itself].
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

/// Resolve `value` against `base` when it is relative.
fn resolve_against(base: &Path, value: &str) -> PathBuf {
    let p = Path::new(value);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// Classify `path` structurally, reading only the filesystem — no git binary.
///
/// Walks `path`'s ancestors (inclusive) to the first `.git`; a `.git`
/// directory is a main worktree, a `.git` regular file is a gitfile whose
/// `gitdir:` target's `commondir` (or `worktrees/` parent) identifies a linked
/// worktree, and a submodule gitfile (`.../modules/...`) is not one. A git folder with
/// `objects` of its own is a whole repository, whatever the folders above it are called.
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
            // FIFO, socket, device: git itself rejects a non-regular gitfile,
            // and opening one could block (T-x0v-01).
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

/// The main worktree of `path` when `path` is inside a git LINKED worktree,
/// else `None`.
///
/// Structural first (filesystem reads only, so the ~5s session poll stays
/// spawn-free for ordinary repositories: a `.git` directory or no `.git` at all
/// never reaches git). Only a gitfile the structural read cannot classify falls
/// back to [`crate::state_reader::git_ops::git_dir_pair`], which differs in
/// its two answers exactly in a linked worktree. This file itself contains no
/// process-spawn site (`tests/spawn_seam_guard.rs`).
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

/// The refusal for `path`, as an `anyhow::Error` carrying the typed
/// [`LinkedWorktreeRefusal`], when it is a linked worktree.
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

/// Add a project to the registry with the given alias and path.
/// Validates that:
/// - alias is unique in the config (the alias itself was judged by
///   [`Alias::new`] — this function no longer carries a predicate of its own)
/// - path exists on disk
/// - path is not a git linked worktree ([`LinkedWorktreeRefusal`], naming the
///   main worktree to register instead)
/// - the folder has no other alias yet, also when it is reached through a symlink
/// - path contains a `.planning/` directory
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
            // Written out rather than defaulted: registering a project lets the
            // dashboard read it, and driving it is a separate deliberate act.
            // `auto_register_from_sessions` reaches this line, so this explicit
            // `None` is what proves discovery can never enrol a project into
            // being driven (D-14, D-15).
            //
            // Written out at the site rather than with a struct-update
            // shorthand on purpose: `..Default::default()` would absorb the next
            // field silently, and the compile error that forced this line to
            // exist is the whole mechanism.
            driver_opt_in: None,
            // A fresh entry carries no unknown fields. Also explicit, for the
            // same reason.
            extra: Default::default(),
        },
    );

    Ok(())
}

/// Add a project to the registry without checking for `.planning/` directory.
/// Used for freshly created projects that don't yet have a `.planning/` folder.
/// "Unchecked" refers to the `.planning/` directory only: the alias is judged by
/// [`Alias::new`] before it can reach this signature, and a git linked worktree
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
            // See `add_project`: never set by any registration path (D-14).
            driver_opt_in: None,
            extra: Default::default(),
        },
    );

    Ok(())
}

/// Record the user's deliberate opt-in for `alias`.
///
/// **This is the only function outside tests that constructs a [`DriverOptIn`],
/// and that uniqueness is the point (D-14).** Because a record can come into
/// existence in exactly one place, a `Some(record)` sitting in a `config.json` is
/// proof of a deliberate user action rather than a bit that could have been
/// flipped from anywhere. `tests/spawn_seam_guard.rs`-style greps can check
/// "constructed once"; they cannot check "every branch remembered to ask".
///
/// The timestamp is
/// `chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)` — the same
/// call the legacy journal run's `finish` made, deliberately not this module's older bare
/// `to_rfc3339()`, so an opt-in stamp and a run's `ended_at` compare directly
/// without normalising.
///
/// **Does not persist.** The caller calls `save_config`, consistently with every
/// other function in this module.
pub fn record_opt_in(config: &mut Config, alias: &str) -> Result<()> {
    let Some(entry) = config.projects.get_mut(alias) else {
        // The carrier is constructed HERE rather than being the parameter type,
        // and the lever is smaller for it. This function has 13 callers across
        // four plans' files, three of which `21-24` may not touch, so changing
        // its signature would collide with a sibling plan's diff in the same
        // wave (prohibition 2, D-21-14). **What that costs, stated rather than
        // smuggled: this protects the MESSAGE, not the PARAMETER — a future
        // caller that formats `alias` itself is not caught. Direction:
        // under-protection, silent. What bounds it: every production path
        // except the legacy rows has already passed `Alias::new`, and the
        // legacy rows are what the escape is for.**
        return Err(project_not_found(
            &crate::text::Untrusted::from_untrusted_source(alias.to_string()),
        ));
    };

    let prompt_inputs = current_prompt_inputs(&entry.path);
    entry.driver_opt_in = Some(DriverOptIn {
        opted_in_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        // Deliberately `None`: this build does not write the legacy key. It is
        // kept on the struct so an older binary that loads and re-saves this
        // config still finds the field it expects, which is what makes the
        // upgrade migration-free. `prompt_inputs` is where the real digest
        // lives, and it covers `CLAUDE.md` along with everything else that
        // reaches a prompt.
        claude_md_digest: None,
        // Named explicitly rather than absorbed through `..Default::default()`,
        // for the reason the comment below records: the next field added must
        // break this line.
        prompt_inputs,
        // A fresh record carries no fields this build does not model.
        extra: Default::default(),
        // Every envelope field is named explicitly as `None` rather than
        // reached for through `..Default::default()`, for the reason
        // `config.rs:41-45` records about the opt-in field itself: the next
        // field added must break this line, not be silently absorbed by it.
        // `None` here means "the envelope's own defaults apply", resolved in
        // the one place they are decided — `EnvelopePolicy::resolve` (D-30).
        branch_namespace: None,
        credential: None,
        pr_cap_per_24h: None,
        pr_cap_per_run: None,
    });

    Ok(())
}

/// Which spawn profile reads a disclosed file.
///
/// **Historical (WR-01).** The digests this labels are recorded at opt-in, but
/// nothing on the launcher path consults them and no popup shows them any more.
///
/// A **disclosure label** that tells a user which of the two spawns will read a
/// file. (It was deliberately kept apart from the in-process executor's spawn
/// profile type, which carried a JSON schema and shaped an argv; that type went
/// in Phase 31.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptProfile {
    /// The bounded model seam: an empty tool set and a suppressed `CLAUDE.md`.
    /// Only the enumerated third-party *strings* from these files reach it, and
    /// only inside the labelled untrusted boundary — never the whole file.
    ModelSeam,
    /// The spawn that actually runs a GSD command. It loads the target
    /// repository's `CLAUDE.md` itself, and this phase does **not** change that.
    Executor,
}

/// The templated entry standing for every per-session handoff the state reader
/// reads. `<key>` is `<session_id>`, `latest.<role_id>` or
/// `claimed.<role_id>.<session_id>` (gsd-core v1.24.0, ADR-4962). Its digest is
/// [`family_digest`], taken over the reader's own bounded enumeration (quick
/// task 261201-89h, I-89h-6).
pub const KEYED_HANDOFF_FAMILY: &str = ".planning/HANDOFF.<key>.json";

/// Every file whose bytes could reach a model prompt, and which profile reads it.
///
/// **Recorded, not consulted (WR-01).** The digests of these files are recorded
/// at opt-in, but nothing on the launcher path consults them and no popup shows
/// them any more; its only reader, the legacy executor gate, went in Phase 31
/// (31-07).
///
/// **This list is the disclosure, and its membership is a correctness property.**
/// The plan's own prohibition rates an under-broad list as exactly as dishonest
/// as an over-broad one, and under-broad is the more dangerous direction: an
/// over-broad list annoys, an under-broad one misleads a user about what reaches
/// the model.
///
/// `HANDOFF` is here in **both** its spellings because `state_reader` reads
/// either (`HANDOFF.json` first, then `HANDOFF.md`), and a list naming only one
/// would be under-broad by exactly one file. The per-session family gsd-core
/// v1.24.0 writes (`HANDOFF.<session_id>.json`, `HANDOFF.latest.<role_id>.json`,
/// `HANDOFF.claimed.<role_id>.<session_id>.json`) is listed too, because
/// `state_reader` reads it into the same `pause_context` (quick task
/// 261201-89h): as ONE templated entry, [`KEYED_HANDOFF_FAMILY`], with an
/// aggregate digest. One entry rather than one per file, because a later
/// handoff under a new name must still be drift (a per-file list recorded at
/// opt-in has no entry for it to be compared against) and the record keeps one
/// entry per list entry. `ProjectState` is parsed from
/// `STATE.md` *and* the `HANDOFF` file; `RoadmapPhase` from `ROADMAP.md` — see
/// the state reader's `Untrusted` fields, which are authoritative for that.
///
/// Absent files are still listed. A file that does not exist at opt-in is
/// recorded with a `None` digest rather than omitted, so that its later
/// appearance is a mismatch — see [`crate::config::PromptInput::digest`].
pub const DISCLOSED_PROMPT_INPUTS: &[(&str, PromptProfile)] = &[
    ("CLAUDE.md", PromptProfile::Executor),
    (".planning/STATE.md", PromptProfile::ModelSeam),
    (".planning/ROADMAP.md", PromptProfile::ModelSeam),
    (".planning/HANDOFF.json", PromptProfile::ModelSeam),
    (".planning/HANDOFF.md", PromptProfile::ModelSeam),
    (KEYED_HANDOFF_FAMILY, PromptProfile::ModelSeam),
];

/// A SHA-256 digest of one file under `project_root`, or `None` if it is absent
/// or unreadable.
///
/// Absent and unreadable are ordinary states for a project, not failures — and
/// they are **not** silently equivalent to "unchanged": `None` is recorded and
/// compared like any other value, so a file appearing or vanishing after opt-in
/// is drift.
fn file_digest(project_root: &Path, relative: &str) -> Option<String> {
    let bytes = std::fs::read(project_root.join(relative)).ok()?;
    Some(crate::journal::sha256_digest(&bytes))
}

/// One SHA-256 over the per-session handoff family under `project_root`, or
/// `None` when it has no member (an absent fixed file's digest, too).
///
/// The manifest is built from the state reader's OWN bounded enumeration
/// ([`crate::state_reader::session_handoffs::keyed_handoff_names`], at most 64
/// grammar-valid names in byte order) and bounded body read
/// ([`crate::state_reader::session_handoffs::read_keyed_handoff_text`]): per
/// name, the name, a NUL, the member's `sha256:` digest or the marker
/// `refused`, and a newline. One enumeration serves both the read and the
/// disclosure, so the disclosure is never narrower than the read: a member
/// appearing, changing or vanishing moves the digest, a member the reader
/// refuses still counts by name, and a name past the 64-name bound the reader
/// never reads moves nothing (quick task 261201-89h, I-89h-6).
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

/// The digest of one disclosed entry: [`family_digest`] for the templated
/// per-session handoff family, [`file_digest`] for every fixed path.
fn input_digest(project_root: &Path, relative: &str) -> Option<String> {
    if relative == KEYED_HANDOFF_FAMILY {
        family_digest(project_root)
    } else {
        file_digest(project_root, relative)
    }
}

/// The disclosed file set with each file's digest as it stands right now.
///
/// Used by `record_opt_in` to snapshot the digests at opt-in. Nothing on the
/// launcher path compares that snapshot with the files later, and no popup shows
/// it (WR-01).
///
/// Reads bytes rather than a `String` so a file that is not valid UTF-8 still
/// digests instead of silently reading as absent — "unreadable" should mean the
/// filesystem refused, not that the content surprised us.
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

/// Why a recorded opt-in no longer covers what would reach a prompt.
///
/// Produced only by [`check_prompt_input_drift`], whose one caller has no
/// production caller (WR-01): nothing on the launcher path consults it.
///
/// Every variant means the same thing to the gate — **re-confirm** — and the
/// variants exist only so the reason can be shown to the user. A gate with one
/// answer for every unclear state has no unclear state left to get wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptInDrift {
    /// The record predates the disclosure entirely (an empty `prompt_inputs`).
    /// A record written before the field existed never showed the user a list,
    /// so it cannot stand as an informed approval of what reaches a prompt.
    NothingDisclosed,
    /// A recorded digest does not carry the `sha256:` prefix.
    ///
    /// Matched on "is not `sha256:`" rather than on "is `fnv1a64:`", which is
    /// load-bearing: the pre-Phase-19 fixture in `config.rs` carries `fnv1a:`,
    /// so an exact legacy-prefix match would sail past a real legacy value
    /// already present in this tree.
    LegacyDigest { path: String, digest: String },
    /// A file this build would read has no entry in the record at all — the
    /// user never saw it, so they never approved it.
    Undisclosed { path: String },
    /// The bytes changed, appeared, or vanished since opt-in.
    Changed { path: String },
}

impl OptInDrift {
    /// A single line naming the file and what happened, for the surface that
    /// tells the user why they are being asked again.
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

/// Whether `opt_in` still covers the bytes that would reach a prompt right now.
///
/// `None` means the recorded approval is still good. `Some(drift)` means
/// re-confirm.
///
/// **It has no caller in this build (WR-01).** Its one caller was the legacy
/// executor gate, which went in Phase 31 (31-07); nothing on the launcher path
/// consults it. Were it consulted, it would have to
/// be at the spawn gate rather than at render time, so that a confirmation
/// screen left open while a `git pull` rewrites `CLAUDE.md` cannot approve
/// bytes that changed underneath it.
pub fn check_prompt_input_drift(project_root: &Path, opt_in: &DriverOptIn) -> Option<OptInDrift> {
    if opt_in.prompt_inputs.is_empty() {
        return Some(OptInDrift::NothingDisclosed);
    }

    // A legacy digest anywhere in the record is checked before any comparison,
    // so a value from a hash family this binary does not compute can never
    // reach the equality test and read as "matches".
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

/// Withdraw the opt-in for `alias`, removing the record entirely.
///
/// Setting the field back to `None` rather than storing a "revoked" marker: the
/// gate asks one question — is there a record? — and a second representation of
/// "no" is a second thing that can be got wrong. Like [`record_opt_in`], this
/// does not persist.
pub fn clear_opt_in(config: &mut Config, alias: &str) -> Result<()> {
    let Some(entry) = config.projects.get_mut(alias) else {
        // Carrier constructed at the call rather than taken as the parameter,
        // for the reason and with the disclosed cost written at
        // [`record_opt_in`]'s matching site.
        return Err(project_not_found(
            &crate::text::Untrusted::from_untrusted_source(alias.to_string()),
        ));
    };
    entry.driver_opt_in = None;
    Ok(())
}

/// Whether `alias` carries an opt-in record.
///
/// A cheap read for the UI (plan 17-07). **Not a gate**: no launch is gated on the
/// record. It feeds only `launcher::push::policy_for` (PR caps and defaults), and a
/// run starts through an explicit `driver launch` or a Driver-tab new run (CTRL-03
/// superseded 2026-10-29, user decision). An unregistered alias answers `false`.
pub fn is_opted_in(config: &Config, alias: &str) -> bool {
    config
        .projects
        .get(alias)
        .is_some_and(|entry| entry.driver_opt_in.is_some())
}

/// Remove a project from the registry by alias.
///
/// **It deliberately touches no UI-side map, and the omission is structural
/// rather than an oversight** (D-27): this module is free functions over a
/// `&mut Config` and has no access to `AppContext`, where the per-alias maps live.
/// They are cleaned in exactly two places, and this sentence exists so the next
/// reader finds them instead of concluding the leak is still open:
///
/// * `ui::screens::delete_confirm::do_remove_project` — the interactive path,
///   which drops them in the same block as `project_states` and `last_refresh`.
/// * `App::prune_driver_maps` — the backstop, on the existing 20-tick block, for
///   every removal that does not go through that screen.
/// # The parameter type IS the fix, and the compiler said so (`21-24`, CR-01)
///
/// This took `alias: &str` and bailed `bail!("Project not found: {}", alias)`,
/// one line below the arm in `src/main.rs` that had already been made to ask
/// whether to escape. `remove`'s SUCCESS echo was asked; its FAILURE echo, one
/// line above, was never asked about — and the failure path is the one with no
/// config prerequisite at all, reachable by any operator typing any argv.
/// Measured at the built binary before the change:
///
/// ```text
/// Error: Project not found: ab^[[31msentM-bM-^@M-.x
/// ```
///
/// — a live ANSI introducer AND a raw `U+202E`, straight from argv to the
/// terminal.
///
/// With the parameter typed, that `bail!` is not merely discouraged but
/// **unwritable**. It was written deliberately against this signature and
/// compiled, and this is the error verbatim — an error this plan saw, replacing
/// the one `src/main.rs:162-173` quoted from memory:
///
/// ```text
/// error[E0277]: `LegacyRegistryKey` doesn't implement `std::fmt::Display`
///    --> src/registry.rs:650:40
///     |
/// 650 |         bail!("Project not found: {}", key);
///     |                                   --   ^^^ `LegacyRegistryKey` cannot be formatted with the default formatter
///     |                                   |
///     |                                   required by this formatting parameter
///     |
/// help: the trait `std::fmt::Display` is not implemented for `LegacyRegistryKey`
///    --> src/registry.rs:216:1
///     |
/// 216 | pub struct LegacyRegistryKey(String);
///     | ^^^^^^^^^^^^^^^^^^^^^^^^^^^^
/// ```
///
/// **D-17-3's accept half is untouched and is measured, not assumed.** The
/// lookup and the removal still run on `as_raw_for_lookup_only()` — byte-for-
/// byte what an older build registered — because removal is the documented
/// recovery route for exactly those rows and a removal that could not name them
/// would make a bad entry permanent.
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

/// Canonicalize a path, falling back to the raw path if canonicalization fails
/// (e.g. broken symlink, permission denied). Equivalent canonical paths are
/// what we use to deduplicate against the registry.
fn canon_or_raw(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Files whose presence directly inside `.planning/` marks a GSD project root.
pub const GSD_PLANNING_MARKERS: [&str; 4] = ["STATE.md", "ROADMAP.md", "PROJECT.md", "config.json"];

/// `root/.planning` is a directory holding at least one
/// [`GSD_PLANNING_MARKERS`] entry as a regular file.
///
/// The `.planning/` folder alone is not enough: gsd-meta-manager writes its own
/// state under `.planning/meta-manager/` (driver direction files and the like),
/// and test fixtures do the same, so a folder that holds only that is not a GSD
/// project. Used by session auto-discovery and by launch-target registration.
/// Manual [`add_project`] deliberately does not use it: the user named the
/// folder and may be about to run `/gsd:new-project` in it (quick 261125-jx7).
pub fn is_gsd_project_root(root: &Path) -> bool {
    let planning = root.join(".planning");
    planning.is_dir()
        && GSD_PLANNING_MARKERS
            .iter()
            .any(|marker| planning.join(marker).is_file())
}

/// Canonicalize a temp dir for the temp-dir guard, or `None` when the result
/// cannot serve as a prefix: an empty or relative path, or the filesystem root
/// (no parent). An empty path is a prefix of every path, and `/` would refuse
/// every root, so a degenerate value disables the guard instead.
fn temp_guard_root(raw: &Path) -> Option<PathBuf> {
    let canon = canon_or_raw(raw);
    (canon.is_absolute() && canon.parent().is_some()).then_some(canon)
}

/// The canonical system temp dir (`std::env::temp_dir`, which respects
/// `TMPDIR`), or `None` when it is degenerate. Canonicalization matters on
/// macOS, where `/var` is a symlink to `/private/var` and session cwds arrive
/// canonical.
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

/// The trees gsd-meta-manager creates under [`GSDMM_DATA_SUBDIR`]: one-off clones
/// (`oneoff`), the driver's per-run state and push mirrors (`driver`) and the
/// envelope ledgers (`envelope`). They mirror `oneoff::store::oneoff_root`,
/// `launcher::config_dir::driver_root` and `envelope::envelope_root`, which are
/// not callable from this portable module (the first two are linux/macos only);
/// the unix-only test `the_guard_names_the_trees_the_run_locators_use` pins these
/// names to those locators, so a rename breaks that test, not production.
const GSDMM_RUN_TREES: [&str; 3] = ["oneoff", "driver", "envelope"];

/// The canonical real `dirs::data_local_dir()/gsd-meta-manager`, or `None`
/// without a platform data dir.
pub(crate) fn gsdmm_data_root() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| canon_or_raw(&d.join(GSDMM_DATA_SUBDIR)))
}

/// `root` lies inside gsd-meta-manager's own data dir: a one-off clone, a land
/// attempt, a driver mirror or an envelope tree.
///
/// True when `root` has a `gsd-meta-manager` path component directly followed by
/// one of [`GSDMM_RUN_TREES`], or when `data_root` is `Some` and `root` starts
/// with it. Both halves compare whole components, so `gsd-meta-manager-x/oneoff`
/// and a project merely named `gsd-meta-manager` do not match.
///
/// The structural half catches another gsd-meta-manager process's relocated data
/// dir (the test harness's `target/tmp/hx7-mask` clone that leaked into the
/// registry as `work`); the real-root half catches a symlinked app dir. It is not
/// a parameter of the injectable entry point because its structural half reads
/// no environment and the real data root never holds a test fixture [inferred].
/// `GSD_MM_ENVELOPE_ROOT` is deliberately not consulted, so a stray override
/// cannot make real projects unregistrable (quick 261125-kfc).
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

/// Derive an alias from a path's file name (lowercased), SANITIZED to the
/// identity alphabet. Falls back to `"project"`.
///
/// **Sanitizing rather than refusing is the right direction here, and the
/// reason is that a folder name is not an identity** (D-19-2). [`Alias::new`]
/// refuses a value outside the alphabet because the user TYPED it and can type
/// another; this function is handed whatever the filesystem happens to hold, by
/// auto-registration the user did not ask a question about. Refusing there would
/// drop a real project on the floor.
///
/// So a disallowed character maps to `'-'`, repeats collapse, and the result is
/// trimmed of leading/trailing separators. A name that sanitizes to nothing —
/// every character outside the alphabet, e.g. an all-Cyrillic folder — falls
/// back to `"project"` rather than to `""` or to a bare run of separators.
/// Without that last step `unique_alias` would grow `"-"` into `"-2"`, `"-3"`,
/// queueing every such folder under one meaningless prefix; `"project"` at least
/// says what it is and collides into `project-2` like any other duplicate.
/// Pinned by
/// `a_folder_named_in_a_non_latin_script_derives_a_usable_alias_or_refuses_with_the_hint`.
///
/// The result still passes through [`Alias::new`] at the call site — this
/// sanitizer is a convenience, not a second judgment.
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

/// Pick an alias that doesn't collide with existing keys. If `base` is free,
/// returns it as-is; otherwise tries `base-2`, `base-3`, … up to `base-999`.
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
    // Pathological fallback — should never happen in practice
    format!("{}-{}", base, chrono::Utc::now().timestamp())
}

/// The canonical project root a session cwd points at, or `None` to skip the
/// session. Auto-discovery only (quick 260926-0u3); manual add never calls it.
///
/// `cwd` is already canonical. Resolution order:
/// 1. Structural: `cwd` is inside a git linked worktree (the worktree root or
///    any subdirectory — the classifier walks ancestors) -> its MAIN worktree
///    (UD-1, UD-2).
/// 2. Path heuristic: `cwd` carries a `.claude/worktrees/agent-*` segment that
///    git does not (or no longer) recognise -> the prefix before the outermost
///    such segment, but only when that prefix is NOT itself a linked worktree
///    (UD-3; [inferred, per brief] no second-level resolution).
/// 3. `cwd` under an already-registered project's `.claude/worktrees/` -> skip;
///    the prefix is registered, so resolving would be a no-op (x0v's skip).
/// 4. Otherwise `cwd` itself — today's direct rule. A plain subdirectory of a
///    MAIN worktree is not walked up [inferred].
fn discovery_root(cwd: &Path, registered: &HashSet<PathBuf>) -> Option<PathBuf> {
    // `debug`, not `warn`: the poll runs every ~5s [inferred].
    if let Some(main_worktree) = linked_worktree_main(cwd) {
        tracing::debug!(
            path = %cwd.display(),
            main_worktree = %main_worktree.display(),
            "auto-register: session in a git linked worktree resolves to its main worktree",
        );
        return Some(canon_or_raw(&main_worktree));
    }
    if let Some(prefix) = crate::agents::worktrees::claude_agent_worktree_prefix(cwd) {
        // An empty prefix (a relative cwd that failed to canonicalize) names
        // no project; skip rather than fall through to registering the
        // agent-shaped cwd itself [inferred].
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

/// Scan active agent sessions (Claude or Codex) and auto-register the GSD
/// project each session's `working_dir` points at.
///
/// Per session: a cwd exactly equal to a registered project's canonical path
/// is skipped at once [inferred: keeps the ~5s poll as cheap as before]. Every
/// other cwd is resolved by [`discovery_root`] — a git linked worktree (or any
/// subdirectory of one) resolves to its MAIN worktree, a `.claude/worktrees/agent-*`
/// path git does not recognise resolves to its prefix, anything else is the
/// cwd itself (a plain subdirectory of a main worktree is not walked up
/// [inferred]). The resolved root must be a GSD project root
/// ([`is_gsd_project_root`]) outside the system temp dir
/// ([`system_temp_root`]) and outside gsd-meta-manager's own data dir
/// ([`is_in_gsdmm_data_dir`], quick 261125-kfc), and must not already be
/// registered.
///
/// Returns the list of `(alias, root)` pairs that were newly added, where
/// `root` is the canonical RESOLVED root — not the session cwd — and the alias
/// is derived from the root's directory name. Callers are responsible for
/// persisting the config and starting file watchers on the new entries.
///
/// Dedup is canonical-path based on the resolved root — paths that resolve to
/// the same target (symlinked variants, trailing slashes, and every concurrent
/// worktree session of one project) register at most once per call and won't
/// double-register if already present in the config.
pub fn auto_register_from_sessions(
    config: &mut Config,
    sessions: &[ClaudeSession],
) -> Vec<(String, PathBuf)> {
    let temp_root = system_temp_root();
    auto_register_from_sessions_with_temp_root(config, sessions, temp_root.as_deref())
}

/// [`auto_register_from_sessions`] with the temp-dir guard's root as a
/// parameter, so tests (whose fixtures live under the system temp dir) can pass
/// `None` without mutating `TMPDIR`. `None` disables the temp-dir guard; the
/// marker rule and the data-dir rule always apply. A resolved root under
/// `temp_root` is never registered (quick 261125-jx7), and neither is one inside
/// gsd-meta-manager's own data dir (quick 261125-kfc).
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

        // A git linked worktree (e.g. a GSD executor's
        // `.claude/worktrees/agent-*`) is never registered itself: it resolves
        // to its main worktree, which registers instead. Quick 260926-0u3 —
        // a user decision superseding 260925-x0v's [inferred] choice to skip
        // the worktree even when its main was unregistered.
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
        // A resolved root passes the same worktree gate a direct cwd passed
        // inside `discovery_root` (UD-1c). `add_project` would refuse a linked
        // worktree anyway; this pre-check keeps an `add_project failed` warning
        // off every ~5s poll.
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

        // The derived alias goes through the same judgment as a typed one
        // (D-17-2). A discovered folder whose NAME carries format characters —
        // real for some scripts — is skipped here and registers only under an
        // alias the user chooses explicitly; auto-registration must not be the
        // one route that admits a key the envelope seam would refuse.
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
            // RAW (`as_str`). A log line is a machine record read by grep and by
            // whoever is debugging a registration that did not happen, and it
            // has to carry the bytes that were actually used as the key. It is
            // not a terminal cell an operator reads a name off, which is the
            // question `display_identity` answers.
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
    LinkedWorktree {
        /// The main worktree the entry belonged to.
        main_worktree: PathBuf,
    },
    /// The path no longer exists and is shaped like an agent worktree
    /// (`.claude/worktrees/agent-*`, or under another registered project's
    /// `.claude/worktrees/`).
    MissingAgentWorktree,
}

/// One registry entry removed by [`prune_worktree_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrunedEntry {
    /// The registry key, raw.
    pub alias: String,
    /// The registered path.
    pub path: PathBuf,
    /// Why it was removed.
    pub reason: PruneReason,
}

/// Remove registry entries that are git linked worktrees, or missing paths
/// shaped like `.claude/worktrees/<x>`, from `config`. Returns what was removed,
/// alias-sorted. Does NOT save (quick 260925-x0v).
///
/// Every entry is judged against the ORIGINAL entry set before anything is
/// removed, so no entry is judged against another that is itself being pruned
/// in the same pass. A missing path that is not worktree-shaped is always kept
/// — a temporarily unmounted project must survive — and an existing directory
/// under `.claude/worktrees/` that is not a linked worktree is kept too.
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

/// Whether [`prune_worktree_entries`] would remove `alias`, touching no other
/// project's folder as long as this one exists (quick 261222-ih3: the launch
/// target is probed before the first frame, the others after it).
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

/// [`crate::config::load_config`], then [`prune_worktree_entries`], saving the
/// config exactly once when anything was pruned (quick 260925-x0v).
///
/// **Why this is a separate function and not inside `load_config`:**
/// `load_config` is also called from the envelope `PreToolUse` hook path
/// (`src/envelope/hooks.rs`) and from `src/envelope/cred.rs`, which must never
/// write the config — a guard-path process must not rewrite `config.json` under
/// a running TUI — and the `src/config.rs` fixtures rely on its purity. Only the
/// CLI `add`/`list` arms call this, and the TUI launch when a stale entry could
/// change which project it opens (`App::resolve_launch`); otherwise the TUI prunes
/// after its first frame (`App::start_housekeeping`).
///
/// Each pruned entry is logged with `tracing::warn!`. A save failure is logged
/// too, and the pruned in-memory config is still returned [inferred: a
/// read-only config location must not block startup; the prune simply retries
/// on the next launch]. A missing file yields `Config::new()` and is not
/// created.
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

/// A FAKE linked-worktree layout built with `std::fs` alone — no git binary, so
/// it is usable from any in-source test module (none of which may spawn; see
/// `tests/spawn_seam_guard.rs`). Quick 260925-x0v.
#[cfg(test)]
pub(crate) mod worktree_fixture {
    use std::path::{Path, PathBuf};

    /// Under `root`: `main/.git/` (a directory) with admin dir
    /// `main/.git/worktrees/agent-x/commondir` = `../..`, `main/.planning/`,
    /// and the worktree `main/.claude/worktrees/agent-x/` whose `.git` is the
    /// gitfile `gitdir: <abs main>/.git/worktrees/agent-x`, plus its own
    /// `.planning/`. Returns canonical `(main, worktree)`.
    pub(crate) fn fake_linked_worktree(root: &Path) -> (PathBuf, PathBuf) {
        let root = root.canonicalize().expect("canonical root");
        let main = root.join("main");
        make_gsd_project(&main);
        let worktree = add_fake_worktree(&main, "agent-x");
        (main, worktree)
    }

    /// `dir/.planning/STATE.md`: a GSD marker, so the session auto-registration
    /// marker rule (quick 261125-jx7) accepts `dir`.
    pub(crate) fn make_gsd_project(dir: &Path) {
        std::fs::create_dir_all(dir.join(".planning")).unwrap();
        std::fs::write(dir.join(".planning").join("STATE.md"), "state\n").unwrap();
    }

    /// One more fake linked worktree of `main` (which must already hold a
    /// `.git/` directory or will get one): admin dir
    /// `main/.git/worktrees/<name>` with `commondir` = `../..`, and the
    /// worktree `main/.claude/worktrees/<name>/` holding `.planning/` and the
    /// absolute gitfile `gitdir: <admin>`. Returns the canonical worktree.
    /// Quick 260926-0u3.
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

    // Fixtures live under the system temp dir, which the public entry refuses
    // by design (quick 261125-jx7), so these tests pass no temp root.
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
            // An alias from an older build may hold anything.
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

    /// A FIFO `.git` is classified without being opened — opening it would
    /// block this test forever (T-x0v-01).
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

/// Quick 260926-0u3: a session in a linked worktree (or a subdirectory of
/// one) registers the worktree's MAIN, once, however many sessions are live;
/// the worktree itself never registers. std::fs fixtures only — this file may
/// not spawn (`tests/spawn_seam_guard.rs`); the real-git counterparts live in
/// `tests/registry_worktree_guard.rs`.
#[cfg(test)]
mod worktree_session_discovery_tests {
    use super::worktree_fixture::{add_fake_worktree, fake_linked_worktree, make_gsd_project};
    use super::*;
    use tempfile::tempdir;

    // Fixtures live under the system temp dir, which the public entry refuses
    // by design (quick 261125-jx7), so these tests pass no temp root.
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

    /// UD-6: no entry is, or sits under, a `.claude/worktrees/` dir, and none
    /// classifies as a git linked worktree.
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

    /// [inferred, per brief] a heuristic prefix that is itself a linked
    /// worktree registers nothing — no second-level resolution to its main.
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

/// The GSD-root marker rule and the system-temp-dir guard of session
/// auto-registration (quick 261125-jx7). `std::fs` only; no env mutation (tests
/// run in parallel), which is why the temp root is a parameter.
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

    /// The exact shape of the launcher test fixture that was auto-registered:
    /// only gsd-meta-manager's own state under `.planning/meta-manager/`.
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

    // Fixtures live under the system temp dir, which the public entry refuses
    // by design (quick 261125-jx7), so these tests pass no temp root.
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

    /// `display_identity` applied twice equals `display_identity` applied once.
    ///
    /// **This is what licensed removing the outer escape at `src/main.rs`'s
    /// former `judged_alias_or_exit`** (D-21-3, 21-21; the function itself went
    /// with the envelope re-entry arms in Phase 31). That site used to wrap
    /// `refusal.to_string()` in a second `display_identity` call while
    /// `Display for AliasRefusal` now escapes at the producer. Deleting the
    /// outer call is only behaviour-preserving if the function is idempotent
    /// over its own output — so that is ASSERTED here rather than assumed, over
    /// the imported hostile fixtures rather than over a literal chosen to
    /// agree with it.
    ///
    /// It also states the property that makes `shown()` safe to apply at a
    /// render site whose input may already have passed through another one.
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

    /// `..` and `.` still reach [`AliasRefusal::NotPlainComponent`].
    ///
    /// **The pin certifies more than the message** (WR-04, D-21-5). `Alias::new`
    /// places the identity-ALPHABET clause (clause 4, D-19-2) ABOVE the
    /// structural path-component clause (clause 5). `.` and `-` and `_` are all
    /// inside that alphabet, so `".."` and `"."` pass clause 4 and fall through
    /// to clause 5 — which is what makes them the ONLY two values that still
    /// reach this variant, and what makes this test the certificate that the
    /// alphabet clause did NOT subsume the structural one. That non-subsumption
    /// is 21-19 truth 3's load-bearing claim, and before this test it had zero
    /// consumers: measured with
    /// `rtk proxy grep -rn "NotPlainComponent" src/ tests/`, the
    /// `AliasRefusal` variant had exactly three occurrences — its declaration,
    /// its `Display` arm and its construction — all in this file, and none in a
    /// test.
    ///
    /// Kept and pinned rather than retired: it is the only place the traversal
    /// invariant is stated in a refusal a user can read.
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

        // The other direction, so "reaches it" is not mistaken for "reaches it
        // for everything": a value outside the alphabet must be refused by
        // clause 4, ABOVE this one, because that message carries the product
        // trade and the recovery route.
        let outside = Alias::new("d\u{e9}mo").expect_err("a non-ASCII alias is refused");
        assert!(
            matches!(outside, AliasRefusal::OutsideIdentityAlphabet { .. }),
            "a non-ASCII alias must read the message that names the trade and the \
             `remove` recovery route, not the structural one. Got: {outside:?}"
        );
    }

    /// The one producer escapes, so no consumer has to (D-21-3, CR-01).
    ///
    /// `src/main.rs`'s two remaining refusal echoes — `Commands::Add` and
    /// `EnvelopeAction::Scan` — do nothing but `eprintln!("Error: {refusal}")`.
    /// This is what makes that safe, and it is asserted against the type rather
    /// than against those two call sites, which is the whole point: an echo
    /// added tomorrow inherits it without being named here.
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

    // -----------------------------------------------------------------------
    // ONE control over BOTH error types and BOTH halves of `remove` (`21-24`)
    // -----------------------------------------------------------------------

    /// Whether `c` is in the terminal-CONTROL class — **derived from the ONE
    /// production spelling of that class, never restated.**
    ///
    /// [`crate::text::strip_terminal_controls`] is the only place `ESC` / C0 /
    /// `DEL` / C1 is written down in this tree. A test that re-listed those
    /// ranges would be a SECOND spelling of a class the project derives for
    /// itself — the exact defect `registry.rs:88-101` recorded about
    /// `core::char::is_printable`, committed in a test instead of in a library.
    /// So the question is asked of the production function: a character is in
    /// the class exactly when stripping changes it.
    fn is_terminal_control_char(c: char) -> bool {
        let mut buf = [0u8; 4];
        let one: &str = c.encode_utf8(&mut buf);
        crate::text::strip_terminal_controls(one) != one
    }

    /// A registry holding exactly `key`, built without going through
    /// [`Alias::new`] — which is the point, because every value this control
    /// cares about is one this build's alphabet refuses.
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

        // The real `Remove` path, BOTH halves. The MISS is CR-01's own path —
        // the one with no config prerequisite at all, reachable by any operator
        // typing any argv.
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

        // The two functions whose SIGNATURES could not change in this wave and
        // that therefore reach the producer at a smaller lever. They are in the
        // subject list precisely because the lever is smaller: the message half
        // is what this control can bound, and it does.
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

    /// **ONE control, so the next alias-carrying variant inherits the assertion
    /// rather than the discipline** (`21-24`, T-21-24-06).
    ///
    /// Round 8 fixed `impl Display for AliasRefusal` and stopped; its two
    /// sibling error types carried the same values on the same commands and
    /// shipped raw. That is this phase's defining failure mode — closing a
    /// defect class by enumerating one level down — and a per-type test would
    /// have been the same mistake a third time. So there is one control, its
    /// subjects are gated by a wildcard-free `match` over each enum, and both
    /// halves of `remove` are driven through the REAL functions rather than
    /// through a re-spelling of them.
    ///
    /// **Three assertions, in this order, and the order is the design.**
    ///
    /// 1. **Non-vacuity of the corpus, in BOTH classes separately.** At least
    ///    one member must be changed by the invisible-formatting half and at
    ///    least one by the control half. Without this, replacing the corpus with
    ///    an all-ASCII one — or simply forgetting the `ESC` witness — would make
    ///    every assertion below pass while proving nothing, which is exactly how
    ///    six rounds of this phase's fixtures passed. **What it reports when the
    ///    corpus IS replaced by an all-ASCII one was measured, not assumed** —
    ///    the corpus was temporarily swapped for `[("demo","demo"),
    ///    ("run","run")]` with both witnesses de-clawed, and this fired:
    ///
    ///    ```text
    ///    no corpus member carries an invisible-formatting character, so
    ///    assertion 3's first half is about a corpus that could not fail
    ///    ```
    /// 2. **Arrival.** Each clean member appears verbatim in each of its
    ///    messages. A subject whose message stopped naming the value would
    ///    otherwise satisfy assertion 3 by silence.
    /// 3. **The property, BOTH classes.** For each hostile member: zero
    ///    characters satisfying [`crate::text::is_invisible_formatting_char`],
    ///    and zero in the terminal-control class as
    ///    [`crate::text::strip_terminal_controls`] defines it. Neither class
    ///    subsumes the other — `ESC` is `Cc` and in neither `Cf` nor
    ///    `Default_Ignorable` — which is why a site applying one of them is open
    ///    in the other direction (WR-01).
    ///
    /// # Observed RED against the pre-fix tree, verbatim
    ///
    /// The same control, with ONLY its construction adapted to the pre-retype
    /// field types, was run against a throwaway copy of this tree at
    /// `d712061` (created outside the repository, run, deleted):
    ///
    /// ```text
    /// 58 of 88 subject/value pairs leaked a raw character (42 invisible-class, 16 control-class):
    ///   [invisible] OptInError::UnknownAlias carried ['\u{202e}'] from "demo\u{202e}"
    ///   [invisible] remove (miss) carried ['\u{202e}'] from "demo\u{202e}"
    ///   [control]   OptInError::UnknownAlias carried ['\u{1b}'] from "ev\u{1b}[31mil"
    ///   [control]   remove (hit) echo carried ['\u{1b}'] from "ev\u{1b}[31mil"
    ///   [control]   remove (miss) carried ['\u{9b}'] from "a\u{9b}31mb"
    /// ```
    ///
    /// Both classes, both error types, and both halves of `remove`. A second
    /// red was then taken in the other direction against the FIXED tree, by
    /// replacing exactly one `escaped(alias)` in `impl Display for OptInError`
    /// with `alias.as_raw_for_logic_only()`:
    ///
    /// ```text
    /// OptInError::UnknownAlias carried ['\u{200b}'] from "demo\u{200b}" into its own message.
    /// ```
    ///
    /// # The residual, with its direction
    ///
    /// This covers the messages these two enums and the `remove` path PRODUCE.
    /// It does **not** cover a caller that reads
    /// `err.alias.as_raw_for_logic_only()` and formats the bytes itself. The
    /// carrier makes that a deliberate, greppable act rather than an accident —
    /// which is the property the type was built for — but this control does not
    /// see it. **Direction: under-detection, silent. What bounds it:**
    /// `as_raw_for_logic_only` is the only route to the bytes and it appears in
    /// a diff.
    ///
    /// It also does not cover `record_opt_in`/`clear_opt_in`'s PARAMETER, only
    /// their message: their signatures could not change in this wave, so a
    /// future caller that formats the alias itself is not caught. **Direction:
    /// under-protection, silent** — disclosed at both call sites in this file.
    #[test]
    fn a_refusal_never_carries_a_raw_control_or_invisible_character() {
        use crate::test_support::LOOK_ALIKE_PAIRS;
        use crate::text::{is_invisible_formatting_char, render_for_terminal};

        // Imported, never respelled (D-21-6) — plus two locally-built witnesses
        // for the class `LOOK_ALIKE_PAIRS` does not carry, each spelled as a
        // `\u{...}` escape because no raw control character appears in this
        // tree's source.
        let corpus: Vec<(String, String)> = LOOK_ALIKE_PAIRS
            .iter()
            .map(|(clean, hostile)| ((*clean).to_string(), (*hostile).to_string()))
            .chain([
                // ESC — the ANSI/OSC introducer. Measured at the built binary
                // before this plan: `list` printed `ev^[[31mil` for this exact
                // key, a live colour sequence from a row on disk.
                ("ev[31mil".to_string(), "ev\u{1b}[31mil".to_string()),
                // C1 — `U+009B` is the single-character CSI, a one-codepoint
                // equivalent of `ESC [`. Stripping `ESC` alone leaves the same
                // capability reachable by another spelling (WR-06).
                ("a31mb".to_string(), "a\u{9b}31mb".to_string()),
            ])
            .collect();

        // 1. NON-VACUITY, per class. An implication over a corpus that cannot
        //    fail is vacuously true.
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
            // 2. ARRIVAL — before the property, so a subject that stopped
            //    naming the value fails HERE rather than passing by silence.
            for (subject, message) in messages_for(clean) {
                assert!(
                    message.contains(clean),
                    "{subject} does not name the clean value {clean:?} at all: \
                     {message:?}. A refusal that drops the value it refused is \
                     not actionable, and it would pass the absence assertions \
                     below by silence"
                );
            }

            // 3. THE PROPERTY, both classes.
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
            // Four since quick 261029-1dp (five since Phase 31, nine before
            // 31-07): `UnrecognizedRuntime` went with the dead `AgentRuntime`
            // key, and the four `OptInError` subjects with the retired
            // in-process executor. Re-measured, not relaxed.
            subjects_seen == corpus.len() * 4,
            "only {subjects_seen} subject/value pairs were checked across \
             {} corpus members. Each member must reach all FIVE subjects — \
             `UnrecognizedRuntime`, both halves of `remove`, and the two \
             opt-in functions — or a subject has silently dropped out of the \
             list this control checks",
            corpus.len()
        );
    }

    /// Two aliases that render identically cannot both name a project.
    ///
    /// **The pass-6 CR-01 registry half, which is the genuinely new surface.**
    /// Measured against the unfixed tree: `add_project("demo")` → `Ok`,
    /// `add_project("demo\u{200b}")` → `Ok`, two entries in `config.json`, two
    /// driver opt-ins, two envelope roots, one rendering. The refusal now lands
    /// at the constructor, so the second call cannot be made at all.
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

    /// **The finite direction at the registration seam** (D-19-2).
    ///
    /// The look-alike sweep above refuses by DENY-list, and this phase spent six
    /// rounds proving a deny-list can always be one code point short: pass 7
    /// registered nine keys all rendering as `demo`. This pins the other
    /// direction — a value outside `[A-Za-z0-9._-]` is refused because it is not
    /// in the alphabet, not because someone remembered its code point.
    ///
    /// The Cyrillic case is the one the deny-list could NEVER have caught: it
    /// carries nothing invisible at all. `"\u{434}\u{435}\u{43c}\u{43e}"` renders
    /// as `демо`, which is not `demo` — but `carries_invisible_formatting` is
    /// explicitly not a homoglyph defence (TR39 is carved out and stays carved
    /// out), and the alphabet closes the identity half of that harm for free by
    /// admitting no non-ASCII letter at all.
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

        // The message carries the product trade and the recovery route — this is
        // the one refusal in the enum that reports a CHOSEN narrowing rather
        // than a value that was never legitimate, so the user is owed both.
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

    /// **`derive_alias`'s residual, pinned rather than left to the sanitizer's
    /// ordering.**
    ///
    /// Mapping disallowed characters INTO the alphabet is the right direction
    /// for a DERIVED alias — a folder name is not an identity, and refusing
    /// would drop a real project on the floor during auto-registration. But an
    /// all-non-ASCII folder name has a failure the refusal path does not: it
    /// sanitizes to a run of separators, so `"-"` registers as a legal-but-
    /// meaningless alias and [`unique_alias`] then grows it into `"-2"`, `"-3"`,
    /// queueing every such folder under one prefix. `""` would fall through the
    /// emptiness filter instead.
    ///
    /// What this forbids is that silent third outcome. Either branch of the
    /// contract is acceptable and the pin names whichever the sanitizer's
    /// ordering produces.
    ///
    /// It lives in this module rather than in `tests/registry_test.rs` because
    /// `derive_alias` is private.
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

        // The ASCII path is unchanged, including the separator mapping that
        // used to leave a space in and get refused as `Whitespace` downstream.
        assert_eq!(derive_alias(Path::new("/tmp/MyApp")), "myapp");
        assert_eq!(derive_alias(Path::new("/tmp/my app")), "my-app");
    }

    /// The invariant, asserted rather than documented: an `Alias` can always
    /// name its own envelope root. A registration that admitted a value the
    /// envelope seam refuses is WR-06's falsehood generator.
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

        // Second precision, RFC3339, `Z` — the shape the legacy journal run wrote,
        // so an opt-in stamp and a run's `ended_at` compare without normalising.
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

        // **Rewritten in the commit that falsified it** (the `dry_run.rs:78-83`
        // precedent). This previously asserted `claude_md_digest` was `Some`
        // with an `fnv1a64:` prefix. Phase 21 stopped writing that key — the
        // digest moved to `prompt_inputs` and became SHA-256, because a
        // re-confirmation prompt is a security affordance and FNV-1a says in
        // its own documentation that it is not a security control (C-4).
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

    // --- quick-261201-89h: the per-session handoff family ------------------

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
