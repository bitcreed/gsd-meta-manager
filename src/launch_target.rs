//! Resolves the CLI's `<alias|path>` target: an exact alias, else the path's registered project or
//! nearest registered ancestor.
//! All filesystem access lives here, keeping `async fn main` free of it
//! (`tests/async_blocking_guard.rs`).

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::registry;
use crate::text::render_for_terminal;

/// `Display` is the only producer of the message and escapes target and path there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchTargetError {
    /// Neither a registered alias nor an existing path.
    NotFound { target: String },
    /// An existing path under no registered project root; `path` is canonical.
    Unregistered { target: String, path: PathBuf },
}

impl LaunchTargetError {
    /// The hint under the error; for an existing folder it reads it and can run git.
    pub fn suggestion(&self, config: &Config) -> String {
        match self {
            LaunchTargetError::NotFound { .. } => "Register the project first: \
                 gsd-meta-manager add <path>   (registered aliases: gsd-meta-manager list)"
                .to_string(),
            LaunchTargetError::Unregistered { path, .. } => unregistered_hint(config, path),
        }
    }
}

/// One terminal-safe shell word for a command printed to be copied: control and bidi characters are
/// escaped, then quoted if needed.
pub fn shell_word(text: &str) -> String {
    let shown = render_for_terminal(text).to_string();
    let plain = !shown.is_empty()
        && shown
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:@%+=,-".contains(c));
    if plain {
        shown
    } else {
        format!("'{}'", shown.replace('\'', "'\\''"))
    }
}

/// Asks what [`registry::add_project`] asks, in its order, so the `add` it names is not refused.
fn unregistered_hint(config: &Config, path: &Path) -> String {
    let Some(main) = registry::linked_worktree_main(path) else {
        return add_hint(config, path);
    };
    let shown = main.display().to_string();
    match resolve_launch_target(config, &shown, Path::new("")) {
        Ok(alias) => format!(
            "It is a git linked worktree of the project '{0}': use the alias {0}",
            render_for_terminal(&alias)
        ),
        Err(_) => format!(
            "It is a git linked worktree of {}. {}",
            render_for_terminal(&shown),
            add_hint(config, &main)
        ),
    }
}

/// [`unregistered_hint`] for a `path` that is not a linked worktree.
fn add_hint(config: &Config, path: &Path) -> String {
    let shown = path.display().to_string();
    if !path.join(".planning").is_dir() {
        return format!(
            "There is no .planning/ directory in {}, so it is not a GSD project",
            render_for_terminal(&shown)
        );
    }
    let word = shell_word(&shown);
    let name = path.file_name().and_then(|name| name.to_str());
    if name.is_some_and(|name| {
        registry::Alias::new(name).is_ok() && !config.projects.contains_key(name)
    }) {
        return format!("Register it first: gsd-meta-manager add {word}");
    }
    let alias = registry::unique_alias(config, &registry::derive_alias(path));
    format!(
        "Its folder name is taken or not allowed as an alias, so register it under another: \
         gsd-meta-manager add {word} {}",
        shell_word(&alias)
    )
}

impl std::fmt::Display for LaunchTargetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LaunchTargetError::NotFound { target } => write!(
                f,
                "'{}' is not a registered project alias or an existing path",
                render_for_terminal(target)
            ),
            LaunchTargetError::Unregistered { target, path } => write!(
                f,
                "'{}' ({}) is not inside any registered project",
                render_for_terminal(target),
                render_for_terminal(&path.display().to_string())
            ),
        }
    }
}

impl std::error::Error for LaunchTargetError {}

/// `cwd` is a parameter so parallel tests decide what a relative target is relative to.
pub fn resolve_launch_target(
    config: &Config,
    target: &str,
    cwd: &Path,
) -> Result<String, LaunchTargetError> {
    let not_found = || LaunchTargetError::NotFound {
        target: target.to_string(),
    };

    // A blank target is refused: `cwd.join("")` is cwd and would silently open it.
    if target.trim().is_empty() {
        return Err(not_found());
    }

    // Exact alias first, on raw bytes, so a legacy alias stays reachable.
    if config.projects.contains_key(target) {
        return Ok(target.to_string());
    }

    let Ok(canonical_target) = cwd.join(target).canonicalize() else {
        return Err(not_found());
    };

    // `Path::starts_with` compares whole components, so /x/foo never claims /x/foobar.
    let best = config
        .projects
        .iter()
        .filter_map(|(alias, project)| {
            // A root missing from disk falls back to its stored path, so one dead entry cannot
            // block the others.
            let root = project
                .path
                .canonicalize()
                .unwrap_or_else(|_| project.path.clone());
            canonical_target
                .starts_with(&root)
                .then(|| (root.components().count(), alias))
        })
        // Deepest root first; ties go to the smallest alias, because `projects` is a HashMap.
        .min_by(|(depth_a, alias_a), (depth_b, alias_b)| {
            depth_b.cmp(depth_a).then_with(|| alias_a.cmp(alias_b))
        });

    match best {
        Some((_, alias)) => Ok(alias.clone()),
        None => Err(LaunchTargetError::Unregistered {
            target: target.to_string(),
            path: canonical_target,
        }),
    }
}

/// Lets `gsd-meta-manager .` add an unregistered GSD project. `None` when not a GSD root or the
/// folder name is no admissible alias. Unlike discovery, the temp dir is allowed: the user named
/// the folder.
pub fn auto_register(config: &mut Config, path: &Path) -> Option<String> {
    if !crate::registry::is_gsd_project_root(path) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let alias = crate::registry::Alias::new(name).ok()?;
    crate::registry::add_project(config, &alias, path).ok()?;
    Some(alias.as_str().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RegisteredProject;

    fn project(path: &Path) -> RegisteredProject {
        RegisteredProject {
            path: path.to_path_buf(),
            added: "2026-09-30".to_string(),
            driver_opt_in: None,
            extra: Default::default(),
        }
    }

    fn config_with(entries: &[(&str, &Path)]) -> Config {
        let mut config = Config::new();
        for (name, path) in entries {
            config.projects.insert((*name).to_string(), project(path));
        }
        config
    }

    #[test]
    fn an_exact_registered_alias_resolves_to_itself() {
        let config = config_with(&[
            ("alpha", Path::new("/nonexistent/alpha")),
            ("beta", Path::new("/nonexistent/beta")),
        ]);
        assert_eq!(
            resolve_launch_target(&config, "beta", Path::new("/nonexistent")),
            Ok("beta".to_string())
        );
    }

    #[test]
    fn an_unknown_alias_that_is_no_path_is_not_found_with_an_add_hint() {
        let config = config_with(&[("alpha", Path::new("/nonexistent/alpha"))]);
        let err = resolve_launch_target(&config, "no-such-alias", Path::new("/nonexistent"))
            .expect_err("an unknown alias must not resolve");
        assert!(
            matches!(err, LaunchTargetError::NotFound { .. }),
            "got {err:?}"
        );
        assert!(err.to_string().contains("no-such-alias"), "{err}");
        assert!(
            err.suggestion(&config).contains("gsd-meta-manager add"),
            "{}",
            err.suggestion(&config)
        );
    }

    #[test]
    fn a_blank_target_is_refused_rather_than_resolved_as_the_cwd() {
        let tmp = tempfile::TempDir::new().unwrap();
        let config = config_with(&[("here", tmp.path())]);
        for blank in ["", "   ", "\t"] {
            let err = resolve_launch_target(&config, blank, tmp.path())
                .expect_err("a blank target must not open the project at cwd");
            assert!(
                matches!(err, LaunchTargetError::NotFound { .. }),
                "got {err:?}"
            );
        }
    }

    /// T/alpha ("alpha"), T/alpha/nested ("inner"), T/foo ("foo") registered;
    /// T/foobar, T/alpha/src/deep and T/alpha/nested/x unregistered.
    fn path_fixture() -> (tempfile::TempDir, PathBuf, Config) {
        let tmp = tempfile::TempDir::new().unwrap();
        let t = tmp.path().canonicalize().unwrap();
        for dir in ["alpha/nested/x", "alpha/src/deep", "foo", "foobar"] {
            std::fs::create_dir_all(t.join(dir)).unwrap();
        }
        let config = config_with(&[
            ("alpha", &t.join("alpha")),
            ("inner", &t.join("alpha/nested")),
            ("foo", &t.join("foo")),
        ]);
        (tmp, t, config)
    }

    #[test]
    fn dot_inside_a_registered_root_resolves_to_it() {
        let (_tmp, t, config) = path_fixture();
        assert_eq!(
            resolve_launch_target(&config, ".", &t.join("alpha")),
            Ok("alpha".to_string())
        );
    }

    #[test]
    fn an_absolute_root_path_resolves_like_pwd() {
        let (_tmp, t, config) = path_fixture();
        let abs = t.join("alpha").display().to_string();
        assert_eq!(
            resolve_launch_target(&config, &abs, Path::new("/")),
            Ok("alpha".to_string())
        );
    }

    #[test]
    fn a_relative_path_is_joined_onto_the_cwd() {
        let (_tmp, t, config) = path_fixture();
        assert_eq!(
            resolve_launch_target(&config, "alpha/src", &t),
            Ok("alpha".to_string())
        );
    }

    #[test]
    fn a_subdirectory_resolves_to_its_registered_ancestor() {
        let (_tmp, t, config) = path_fixture();
        assert_eq!(
            resolve_launch_target(&config, "src/deep", &t.join("alpha")),
            Ok("alpha".to_string())
        );
    }

    #[test]
    fn the_nearest_registered_ancestor_wins_over_an_outer_one() {
        let (_tmp, t, config) = path_fixture();
        assert_eq!(
            resolve_launch_target(&config, ".", &t.join("alpha/nested/x")),
            Ok("inner".to_string())
        );
    }

    #[test]
    fn ancestry_is_component_wise_so_foo_does_not_claim_foobar() {
        let (_tmp, t, config) = path_fixture();
        std::fs::create_dir(t.join("foobar/.planning")).unwrap();
        let err = resolve_launch_target(&config, "../foobar", &t.join("foo"))
            .expect_err("T/foo is not an ancestor of T/foobar");
        assert_eq!(
            err,
            LaunchTargetError::Unregistered {
                target: "../foobar".to_string(),
                path: t.join("foobar"),
            }
        );
        let hint = err.suggestion(&config);
        assert!(hint.contains("gsd-meta-manager add"), "{hint}");
        assert!(
            hint.contains(&t.join("foobar").display().to_string()),
            "{hint}"
        );
    }

    #[test]
    fn a_nonexistent_path_is_not_found() {
        let (_tmp, t, config) = path_fixture();
        assert!(matches!(
            resolve_launch_target(&config, "does/not/exist", &t),
            Err(LaunchTargetError::NotFound { .. })
        ));
    }

    #[test]
    fn an_exact_alias_takes_precedence_over_a_same_named_path() {
        let (_tmp, t, mut config) = path_fixture();
        std::fs::create_dir_all(t.join("beta-dir")).unwrap();
        config
            .projects
            .insert("x".to_string(), project(&t.join("beta-dir")));
        config
            .projects
            .insert("beta-dir".to_string(), project(&t.join("foo")));
        assert_eq!(
            resolve_launch_target(&config, "beta-dir", &t),
            Ok("beta-dir".to_string()),
            "D-02 step 1: the alias wins before the path reading is tried"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_registrations_and_targets_resolve_through_canonicalization() {
        let (_tmp, t, _config) = path_fixture();
        std::os::unix::fs::symlink(t.join("alpha"), t.join("link")).unwrap();

        // Registered via the symlink, targeted via the real path.
        let via_link = config_with(&[("linked", &t.join("link"))]);
        assert_eq!(
            resolve_launch_target(&via_link, &t.join("alpha/src").display().to_string(), &t),
            Ok("linked".to_string())
        );

        // Registered via the real path, targeted via the symlink.
        let via_real = config_with(&[("real", &t.join("alpha"))]);
        assert_eq!(
            resolve_launch_target(&via_real, "link/src", &t),
            Ok("real".to_string())
        );
    }

    #[test]
    fn two_aliases_at_one_root_tie_break_to_the_smallest_alias() {
        let (_tmp, t, _config) = path_fixture();
        let config = config_with(&[
            ("zeta", &t.join("foo")),
            ("mid", &t.join("foo")),
            ("able", &t.join("foo")),
        ]);
        for _ in 0..8 {
            assert_eq!(
                resolve_launch_target(&config, ".", &t.join("foo")),
                Ok("able".to_string())
            );
        }
    }

    #[test]
    fn a_stale_registered_root_does_not_block_resolving_another() {
        let (_tmp, t, mut config) = path_fixture();
        config
            .projects
            .insert("stale".to_string(), project(&t.join("gone")));
        assert_eq!(
            resolve_launch_target(&config, ".", &t.join("foo")),
            Ok("foo".to_string())
        );
    }

    #[test]
    fn the_error_display_escapes_terminal_controls_in_the_target() {
        let config = Config::new();
        let err = resolve_launch_target(&config, "evil\u{1b}[31mred", Path::new("/nonexistent"))
            .expect_err("unknown");
        assert!(
            !err.to_string().contains('\u{1b}'),
            "a raw ESC reached the message: {:?}",
            err.to_string()
        );
        let unregistered = LaunchTargetError::Unregistered {
            target: "x\u{1b}[31m".to_string(),
            path: PathBuf::from("/tmp/\u{1b}[31m"),
        };
        assert!(!unregistered.to_string().contains('\u{1b}'));
        assert!(!unregistered.suggestion(&config).contains('\u{1b}'));
    }

    #[test]
    fn a_plain_alias_or_path_is_printed_as_is() {
        assert_eq!(shell_word("proj-1"), "proj-1");
        assert_eq!(shell_word("/home/me/proj_a/x.y"), "/home/me/proj_a/x.y");
    }

    #[test]
    fn anything_else_is_single_quoted_and_free_of_control_characters() {
        assert_eq!(shell_word("my proj"), "'my proj'");
        assert_eq!(shell_word("it's"), "'it'\\''s'");
        assert_eq!(shell_word(""), "''");
        let shown = shell_word("a\u{1b}[31m b\u{202e}");
        assert!(shown.starts_with('\'') && shown.ends_with('\''), "{shown}");
        assert!(
            !shown.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{shown:?}"
        );
    }

    fn hint_for(config: &Config, path: &Path) -> String {
        let error = LaunchTargetError::Unregistered {
            target: ".".to_string(),
            path: path.to_path_buf(),
        };
        error.suggestion(config)
    }

    #[test]
    fn the_hint_for_a_folder_without_planning_names_no_command() {
        let (_tmp, t, config) = path_fixture();
        let hint = hint_for(&config, &t.join("foobar"));
        assert!(hint.contains("not a GSD project"), "{hint}");
        assert!(!hint.contains("gsd-meta-manager"), "{hint}");
    }

    #[test]
    fn the_hint_for_an_unusable_folder_name_brings_its_own_alias() {
        let (_tmp, t, config) = path_fixture();
        for (folder, alias) in [("other/alpha", "alpha-2"), ("my app", "my-app")] {
            let path = t.join(folder);
            std::fs::create_dir_all(path.join(".planning")).unwrap();
            let hint = hint_for(&config, &path);
            let path = shell_word(&path.display().to_string());
            let command = format!("gsd-meta-manager add {path} {alias}");
            assert!(hint.ends_with(&command), "{hint}");
        }
    }

    #[test]
    fn the_hint_for_a_linked_worktree_names_its_main_worktree() {
        let tmp = tempfile::TempDir::new().unwrap();
        let (main, worktree) = registry::worktree_fixture::fake_linked_worktree(tmp.path());
        let hint = hint_for(&Config::new(), &worktree);
        let command = format!(
            "gsd-meta-manager add {}",
            shell_word(&main.display().to_string())
        );
        assert!(hint.ends_with(&command), "{hint}");

        let hint = hint_for(&config_with(&[("demo", &main)]), &worktree);
        assert!(hint.contains("'demo'"), "{hint}");
        assert!(!hint.contains("gsd-meta-manager"), "{hint}");
    }

    #[test]
    fn auto_register_adds_a_planning_folder_under_its_folder_name() {
        let tmp = tempfile::TempDir::new().unwrap();
        let root = tmp.path().join("fresh-proj");
        std::fs::create_dir_all(root.join(".planning")).unwrap();
        // Under the temp dir on purpose: the temp guard is session-discovery only.
        std::fs::write(root.join(".planning/STATE.md"), "state\n").unwrap();
        let mut config = Config::new();
        assert_eq!(
            auto_register(&mut config, &root),
            Some("fresh-proj".to_string())
        );
        assert!(config.projects.contains_key("fresh-proj"));
    }

    #[test]
    fn auto_register_refuses_a_planning_folder_without_a_gsd_marker() {
        let empty = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(empty.path().join(".planning")).unwrap();
        let mut config = Config::new();
        assert_eq!(auto_register(&mut config, empty.path()), None);
        assert!(config.projects.is_empty());

        let own_state = tempfile::TempDir::new().unwrap();
        let run = own_state
            .path()
            .join(".planning/meta-manager/drivers/run-1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("DIRECTION.md"), "direction\n").unwrap();
        assert_eq!(auto_register(&mut config, own_state.path()), None);
        assert!(config.projects.is_empty());
    }

    #[test]
    fn auto_register_refuses_a_folder_without_planning() {
        let tmp = tempfile::TempDir::new().unwrap();
        let mut config = Config::new();
        assert_eq!(auto_register(&mut config, tmp.path()), None);
        assert!(config.projects.is_empty());
    }
}
