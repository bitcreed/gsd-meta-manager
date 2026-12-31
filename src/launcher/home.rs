//! The sandbox's `$HOME`: an allowlist, since a denylist leaves every unlisted credential file
//! readable. A size-capped tmpfs with only what a run needs re-bound, derived from the running host
//! by the pure [`home_allowlist`].
//! Binds and masks are the union of default and relocated locations. The git config is not bound: a
//! per-run gitconfig keeps host aliases and helpers from the driver.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::host_dirs::{placement, HostDirs, Placement};

/// Resolved on the host `PATH`; those under `$HOME` are re-bound.
pub const HOME_TOOLS: &[&str] = &[
    "claude", "node", "npm", "npx", "rtk", "cargo", "rustc", "rustup", "git",
];

/// GSD files the hooks and `gsd-tools` read, relative to each Claude root; re-bound read-only when
/// they exist.
pub const CLAUDE_RO_REL: &[&str] = &[
    "agents",
    "commands",
    "skills",
    "gsd-core",
    "get-shit-done",
    "hooks",
    "scripts",
    ".gsd-profile",
];

/// GSD's store and capability ledger, both directly in each GSD home; re-bound read-only when they
/// exist.
pub const GSD_RO_REL: &[&str] = &[".gsd", ".gsd-capabilities.json"];

/// 1 MiB: this tmpfs only hides the root's other contents and gives the re-binds a mount point.
pub const CLAUDE_ROOT_TMPFS_SIZE: u64 = 1_048_576;

/// Not all of `$CARGO_HOME`: `credentials.toml` stays out by construction.
pub const CARGO_RO_REL: &[&str] = &["bin", "env", "config.toml", "config"];

/// A build writes into these: an overlay if bwrap can, else read-only. Never read-write.
pub const CARGO_OVERLAY_REL: &[&str] = &["registry", "git"];

/// 256 MiB; tmpfs pages count against the scope's `MemoryMax=6G`.
pub const HOME_TMPFS_SIZE: u64 = 268_435_456;

pub const CACHE_TMPFS_SIZE: u64 = 1_073_741_824;

pub const RTK_TMPFS_SIZE: u64 = 67_108_864;

pub const GITCONFIG_FILE: &str = "gitconfig";

const CACHE_REL: &str = ".cache";

const RTK_REL: &str = ".local/share/rtk";

/// Relative to a data home (`$XDG_DATA_HOME/rtk`).
const RTK_DATA_REL: &str = "rtk";

/// Never an install root: shared directories. A binary in `.local/bin` or `bin` is bound as a
/// single file, so its siblings stay invisible.
const REFUSED_ROOT_REL: &[&str] = &[
    ".local",
    ".local/share",
    ".local/bin",
    ".config",
    ".cache",
    "bin",
];

const NOTICE_NAMES: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeBind {
    /// `--ro-bind p p`.
    Ro(PathBuf),
    /// `--overlay-src p --tmp-overlay p`: writes land in a throw-away upper layer.
    Overlay(PathBuf),
    /// `--size <size> --tmpfs p`: an empty, size-capped tmpfs.
    Tmpfs { path: PathBuf, size: u64 },
    /// `--symlink target path`: a host symlink stays one, so the tool still finds the files beside
    /// its target.
    Symlink { target: PathBuf, path: PathBuf },
}

impl HomeBind {
    pub fn path(&self) -> &Path {
        match self {
            HomeBind::Ro(path) | HomeBind::Overlay(path) => path,
            HomeBind::Tmpfs { path, .. } | HomeBind::Symlink { path, .. } => path,
        }
    }

    /// Not a tmpfs, nor a symlink, whose target another entry shows.
    fn shows_host(&self) -> bool {
        matches!(self, HomeBind::Ro(_) | HomeBind::Overlay(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolHit {
    pub name: String,
    /// The first executable `PATH` hit.
    pub hit: PathBuf,
    /// Its fully resolved path.
    pub real: PathBuf,
    /// Of `hit`, not of `real`: npm resolves to a script in its package.
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFacts {
    pub home: PathBuf,
    /// `dirs.home == home`.
    pub dirs: HostDirs,
    pub cargo_home: PathBuf,
    pub rustup_home: PathBuf,
    /// This binary, fully resolved.
    pub exe: PathBuf,
    pub tools: Vec<ToolHit>,
    /// Every candidate path of the allowlist that exists on the host.
    pub existing: BTreeSet<PathBuf>,
}

fn strictly_under(path: &Path, home: &Path) -> bool {
    path != home && path.starts_with(home)
}

/// True when `path` is, contains or lies inside a credential directory.
fn touches_mask_dir(path: &Path, facts: &HostFacts) -> bool {
    facts
        .dirs
        .credential_dirs()
        .iter()
        .any(|mask| path.starts_with(mask) || mask.starts_with(path))
}

/// Paths a mask must never cover.
fn protected_paths(facts: &HostFacts) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = facts
        .tools
        .iter()
        .flat_map(|tool| [tool.hit.clone(), tool.real.clone()])
        .collect();
    out.push(facts.exe.clone());
    out.push(facts.cargo_home.clone());
    out.push(facts.rustup_home.clone());
    out
}

/// `~/.cache` and `~/.local/share/rtk` always; the relocated ones when different and safe to cover.
fn per_run_tmpfs(facts: &HostFacts) -> Vec<(PathBuf, u64)> {
    let home = &facts.home;
    let protected = protected_paths(facts);
    let mut out = vec![
        (home.join(CACHE_REL), CACHE_TMPFS_SIZE),
        (home.join(RTK_REL), RTK_TMPFS_SIZE),
    ];
    let relocated = [
        (facts.dirs.cache_home.clone(), CACHE_TMPFS_SIZE),
        (facts.dirs.data_home.join(RTK_DATA_REL), RTK_TMPFS_SIZE),
    ];
    for (path, size) in relocated {
        let usable = matches!(
            placement(&path, home, &protected),
            Placement::UnderHome | Placement::Maskable
        );
        if usable && !out.iter().any(|(known, _)| known == &path) {
            out.push((path, size));
        }
    }
    out
}

/// Refused as a whole bind: `$HOME` or outside it, shared directories, XDG, Claude, GSD and cargo
/// homes, or anything that would expose a credential or per-run tmpfs path.
fn root_refused(root: &Path, facts: &HostFacts) -> bool {
    let home = &facts.home;
    let dirs = &facts.dirs;
    if !strictly_under(root, home)
        || root == facts.cargo_home
        || REFUSED_ROOT_REL.iter().any(|rel| root == home.join(rel))
        || [&dirs.config_home, &dirs.data_home, &dirs.cache_home]
            .iter()
            .any(|dir| root == dir.as_path())
        || dirs.claude_roots().iter().any(|claude| root == claude)
        || dirs.gsd_homes().iter().any(|gsd| root == gsd)
        || touches_mask_dir(root, facts)
    {
        return true;
    }
    dirs.credential_files()
        .iter()
        .any(|file| file.starts_with(root))
        || per_run_tmpfs(facts)
            .iter()
            .any(|(path, _)| path.starts_with(root))
}

/// The grandparent of `real` when its parent is `bin` or `versions`, unless refused. Any other
/// parent may hold unrelated files or tokens, so then only the binary is bound.
pub fn install_root(real: &Path, facts: &HostFacts) -> Option<PathBuf> {
    let parent = real.parent()?;
    let root = match parent.file_name().and_then(|n| n.to_str()) {
        Some("bin" | "versions") => parent.parent()?,
        _ => return None,
    };
    (!root_refused(root, facts)).then(|| root.to_owned())
}

/// Strictly under `$HOME` and clear of every credential directory.
fn admissible(path: &Path, facts: &HostFacts) -> bool {
    strictly_under(path, &facts.home) && !touches_mask_dir(path, facts)
}

/// Before the existence check, ordering and pruning. `overlay` picks the kind of the two build
/// caches.
fn candidates(facts: &HostFacts, overlay: bool) -> Vec<HomeBind> {
    let home = &facts.home;
    let mut out: Vec<HomeBind> = Vec::new();
    let ro = |path: PathBuf, out: &mut Vec<HomeBind>| {
        if admissible(&path, facts) {
            out.push(HomeBind::Ro(path));
        }
    };
    for tool in &facts.tools {
        ro(tool.hit.clone(), &mut out);
        if let Some(root) = install_root(&tool.real, facts) {
            ro(root, &mut out);
        }
    }
    for rel in CARGO_RO_REL {
        ro(facts.cargo_home.join(rel), &mut out);
    }
    for rel in CARGO_OVERLAY_REL {
        let path = facts.cargo_home.join(rel);
        if admissible(&path, facts) {
            out.push(if overlay {
                HomeBind::Overlay(path)
            } else {
                HomeBind::Ro(path)
            });
        }
    }
    ro(facts.rustup_home.clone(), &mut out);
    // Under `$HOME` bound like any entry, elsewhere re-bound read-only so a tmpfs cannot hide it.
    // Never a tmpfs: a GSD home may hold the project.
    for gsd_home in facts.dirs.gsd_homes() {
        for rel in GSD_RO_REL {
            let path = gsd_home.join(rel);
            if path.starts_with(home) {
                ro(path, &mut out);
            } else if !touches_mask_dir(&path, facts) {
                out.push(HomeBind::Ro(path));
            }
        }
    }
    for config_home in facts.dirs.config_homes() {
        ro(config_home.join("rtk"), &mut out);
    }
    // Every Claude root, the configured one and `~/.claude`.
    let protected = protected_paths(facts);
    for root in facts.dirs.claude_roots() {
        match placement(&root, home, &protected) {
            Placement::UnderHome => {
                for rel in CLAUDE_RO_REL {
                    ro(root.join(rel), &mut out);
                }
            }
            Placement::UnderTmp => {
                for rel in CLAUDE_RO_REL {
                    out.push(HomeBind::Ro(root.join(rel)));
                }
            }
            Placement::Maskable => {
                out.push(HomeBind::Tmpfs {
                    path: root.clone(),
                    size: CLAUDE_ROOT_TMPFS_SIZE,
                });
                for rel in CLAUDE_RO_REL {
                    out.push(HomeBind::Ro(root.join(rel)));
                }
            }
            Placement::Unmaskable => {}
        }
    }
    // The shim and bridge run one file: bind its tool root if it has one, else only the file.
    ro(
        install_root(&facts.exe, facts).unwrap_or_else(|| facts.exe.clone()),
        &mut out,
    );
    for (path, size) in per_run_tmpfs(facts) {
        out.push(HomeBind::Tmpfs { path, size });
    }
    out
}

/// Under the runtime directory, or outside `$HOME` under `/run` or `/tmp`: the sandbox's tmpfs
/// mounts hide it.
fn hidden(path: &Path, facts: &HostFacts) -> bool {
    let below_runtime = facts
        .dirs
        .runtime_dir
        .as_ref()
        .is_some_and(|dir| path.starts_with(dir));
    below_runtime
        || (!path.starts_with(&facts.home)
            && ["/run", "/var/run", "/tmp"]
                .iter()
                .any(|dir| path.starts_with(dir)))
}

/// Covered by a `kept` entry with host content, or outside `$HOME` and not hidden.
fn visible(path: &Path, kept: &[HomeBind], facts: &HostFacts) -> bool {
    if hidden(path, facts) || touches_mask_dir(path, facts) {
        return false;
    }
    let covered = |by_host: bool| {
        kept.iter()
            .filter(|bind| bind.shows_host() == by_host)
            .any(|bind| path.starts_with(bind.path()))
    };
    covered(true) || (!path.starts_with(&facts.home) && !covered(false))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HiddenTools {
    /// The hidden `PATH` entry and the directory it resolves to, where the sandbox
    /// shows that directory.
    pub reachable: Vec<(PathBuf, PathBuf)>,
    /// The names of the others.
    pub lost: Vec<String>,
}

/// Sort the tools that `PATH` finds in a hidden place by whether `binds` shows their
/// real directory.
pub fn hidden_tools(facts: &HostFacts, binds: &[HomeBind]) -> HiddenTools {
    let mut out = HiddenTools::default();
    for tool in facts.tools.iter().filter(|tool| hidden(&tool.hit, facts)) {
        match tool.hit.parent() {
            Some(entry) if visible(&tool.dir, binds, facts) => {
                let pair = (entry.to_owned(), tool.dir.clone());
                if !out.reachable.contains(&pair) {
                    out.reachable.push(pair);
                }
            }
            _ => out.lost.push(tool.name.clone()),
        }
    }
    out
}

/// Only existing paths are named (a missing bind aborts bwrap), parents first, nested entries
/// dropped. Outside `$HOME` the read-only `/` shows things already, except a separate Claude root
/// (tmpfs plus GSD entries) and an absolute `$GSD_HOME`.
pub fn home_allowlist(facts: &HostFacts, overlay: bool) -> Vec<HomeBind> {
    let mut picked: Vec<HomeBind> = candidates(facts, overlay)
        .into_iter()
        .filter(|bind| match bind {
            HomeBind::Tmpfs { path, .. } => {
                path.starts_with(&facts.home) || facts.existing.contains(path)
            }
            _ => facts.existing.contains(bind.path()),
        })
        .collect();
    picked.sort_by(|a, b| {
        let key = |bind: &HomeBind| (bind.path().components().count(), bind.path().to_owned());
        key(a).cmp(&key(b))
    });
    let mut kept: Vec<HomeBind> = Vec::new();
    for bind in picked {
        let shadowed = kept.iter().any(|earlier| {
            earlier.shows_host()
                && (earlier.path() == bind.path() || bind.path().starts_with(earlier.path()))
        });
        if !shadowed {
            kept.push(bind);
        }
    }
    let links: Vec<(usize, PathBuf)> = kept
        .iter()
        .enumerate()
        .filter_map(|(at, bind)| {
            let HomeBind::Ro(path) = bind else {
                return None;
            };
            let tool = facts.tools.iter().find(|tool| &tool.hit == path)?;
            (tool.real != tool.hit && visible(&tool.real, &kept, facts))
                .then(|| (at, tool.real.clone()))
        })
        .collect();
    for (at, target) in links {
        let path = kept[at].path().to_owned();
        kept[at] = HomeBind::Symlink { target, path };
    }
    kept
}

/// `user.name`, `user.email`, `init.defaultBranch`, quoted; a value with a line break or NUL is
/// dropped, so it cannot inject a key.
pub fn render_gitconfig(
    name: Option<&str>,
    email: Option<&str>,
    default_branch: Option<&str>,
) -> String {
    fn quote(value: &str) -> Option<String> {
        if value.contains(['\n', '\r', '\0']) {
            return None;
        }
        Some(format!(
            "\"{}\"",
            value.replace('\\', "\\\\").replace('"', "\\\"")
        ))
    }
    let mut out = String::new();
    let user: Vec<(&str, String)> = [("name", name), ("email", email)]
        .into_iter()
        .filter_map(|(key, value)| Some((key, quote(value?)?)))
        .collect();
    if !user.is_empty() {
        out.push_str("[user]\n");
        for (key, value) in user {
            out.push_str(&format!("\t{key} = {value}\n"));
        }
    }
    if let Some(branch) = default_branch.and_then(quote) {
        out.push_str(&format!("[init]\n\tdefaultBranch = {branch}\n"));
    }
    out
}

/// Symlinks in the read-only binds (top level, plus one level into `~/.claude/skills`) whose target
/// no bind shows. Links broken on the host are not reported.
pub fn dangling_symlinks(binds: &[HomeBind]) -> Vec<PathBuf> {
    dangling_within(binds, None, &[])
}

/// With `home`, targets outside it are ignored: the read-only `/` shows them.
fn dangling_within(
    binds: &[HomeBind],
    home: Option<&Path>,
    claude_roots: &[PathBuf],
) -> Vec<PathBuf> {
    let bound: Vec<&Path> = binds
        .iter()
        .filter(|bind| bind.shows_host())
        .map(HomeBind::path)
        .collect();
    let dangles = |link: &Path| -> bool {
        let Ok(target) = std::fs::canonicalize(link) else {
            return false;
        };
        if home.is_some_and(|home| !target.starts_with(home)) {
            return false;
        }
        !bound.iter().any(|root| target.starts_with(root))
    };
    let is_link = |path: &Path| {
        std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in bound.iter().filter(|path| path.is_dir()) {
        let is_skills = dir.file_name().is_some_and(|n| n == "skills")
            && (dir
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == ".claude")
                || dir
                    .parent()
                    .is_some_and(|parent| claude_roots.iter().any(|root| root == parent)));
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if is_link(&path) {
                if dangles(&path) {
                    out.push(path);
                }
            } else if is_skills && path.is_dir() {
                let Ok(inner) = std::fs::read_dir(&path) else {
                    continue;
                };
                for child in inner.filter_map(Result::ok).map(|e| e.path()) {
                    if is_link(&child) && dangles(&child) {
                        out.push(child);
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HomeSetup {
    pub binds: Vec<HomeBind>,
    /// Bound at `~/.gitconfig`.
    pub gitconfig: Option<PathBuf>,
    /// Non-tmpfs entries: the roots a kept user hook may name.
    pub keep_roots: Vec<PathBuf>,
    pub dangling: Vec<PathBuf>,
    pub hidden: HiddenTools,
}

impl HomeSetup {
    /// `bin`, then the host `PATH` with each reachable hidden tool's real directory right after the
    /// entry hiding it, so precedence stays.
    pub fn child_path(&self, bin: &Path, host_path: Option<&OsStr>) -> OsString {
        let mut path = bin.as_os_str().to_owned();
        let Some(host_path) = host_path else {
            return path;
        };
        if self.hidden.reachable.is_empty() {
            path.push(":");
            path.push(host_path);
            return path;
        }
        let mut added: BTreeSet<&Path> = BTreeSet::new();
        for entry in std::env::split_paths(host_path) {
            path.push(":");
            path.push(&entry);
            for (hidden, dir) in &self.hidden.reachable {
                if *hidden == entry && added.insert(dir.as_path()) {
                    path.push(":");
                    path.push(dir);
                }
            }
        }
        path
    }

    /// `None` when every tool is available.
    pub fn hidden_notice(&self) -> Option<String> {
        (!self.hidden.lost.is_empty()).then(|| {
            format!(
                "not available inside the sandbox, because PATH finds them below /run, /tmp \
                 or the runtime directory: {}",
                self.hidden.lost.join(", ")
            )
        })
    }

    /// Count and at most ten names relative to `home`; `None` when nothing dangles.
    pub fn dangling_notice(&self, home: &Path) -> Option<String> {
        if self.dangling.is_empty() {
            return None;
        }
        let names: Vec<String> = self
            .dangling
            .iter()
            .take(NOTICE_NAMES)
            .map(|path| match path.strip_prefix(home) {
                Ok(rest) => format!("~/{}", rest.display()),
                Err(_) => path.display().to_string(),
            })
            .collect();
        let more = self.dangling.len().saturating_sub(NOTICE_NAMES);
        let tail = if more > 0 {
            format!(", and {more} more")
        } else {
            String::new()
        };
        Some(format!(
            "driver launch: {} entries dangle inside the sandbox (their targets are outside the $HOME allowlist): {}{tail}",
            self.dangling.len(),
            names.join(", ")
        ))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod imp {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::{
        candidates, dangling_within, hidden_tools, home_allowlist, render_gitconfig, HomeBind,
        HomeSetup, HostFacts, ToolHit, GITCONFIG_FILE, HOME_TOOLS,
    };
    use crate::atomic_file::write_atomic;
    use crate::launcher::host_dirs::HostDirs;
    use crate::launcher::process::run_bounded;

    const GIT_BUDGET: Duration = Duration::from_secs(5);

    fn which(name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(name))
            .find(|candidate| {
                std::fs::metadata(candidate)
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
    }

    /// An absolute directory from the environment, else `home/<default>`.
    fn dir_from_env(name: &str, home: &Path, default: &str) -> PathBuf {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home.join(default))
    }

    impl HostFacts {
        /// Impure: resolves the directories from the process environment.
        pub fn from_host(home: &Path, exe: &Path) -> HostFacts {
            HostFacts::from_host_with(&HostDirs::from_host(home), exe)
        }

        /// Reads the file system, `PATH`, `CARGO_HOME` and `RUSTUP_HOME`. A symlinked `$HOME` is
        /// handled: resolved paths are re-expressed under its known name.
        pub fn from_host_with(dirs: &HostDirs, exe: &Path) -> HostFacts {
            let home = dirs.home.as_path();
            let home_real = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_owned());
            let rebase = |path: PathBuf| match path.strip_prefix(&home_real) {
                Ok(rest) if home_real != home => home.join(rest),
                _ => path,
            };
            let tools = HOME_TOOLS
                .iter()
                .filter_map(|name| {
                    let hit = which(name)?;
                    let real = rebase(std::fs::canonicalize(&hit).ok()?);
                    let dir = rebase(std::fs::canonicalize(hit.parent()?).ok()?);
                    Some(ToolHit {
                        name: (*name).to_owned(),
                        hit,
                        real,
                        dir,
                    })
                })
                .collect();
            let mut facts = HostFacts {
                home: home.to_owned(),
                dirs: dirs.clone(),
                cargo_home: dir_from_env("CARGO_HOME", home, ".cargo"),
                rustup_home: dir_from_env("RUSTUP_HOME", home, ".rustup"),
                exe: rebase(std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_owned())),
                tools,
                existing: Default::default(),
            };
            facts.existing = candidates(&facts, true)
                .into_iter()
                .map(|bind| bind.path().to_owned())
                .filter(|path| path.exists())
                .collect();
            facts
        }
    }

    /// Run from `/`, so no repository's configuration applies.
    fn git_config_value(key: &str) -> Option<String> {
        let args: Vec<OsString> = vec!["config".into(), "--get".into(), key.into()];
        let out = run_bounded("git", &args, Some(Path::new("/")), &[], GIT_BUDGET)?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8(out.stdout).ok()?;
        let value = text.trim_end_matches(['\n', '\r']);
        (!value.is_empty()).then(|| value.to_owned())
    }

    impl HomeSetup {
        /// Writes the per-run gitconfig into `state_dir` (0600, temp file and rename). `overlay` is
        /// [`crate::launcher::host::HostCaps::overlay`].
        pub fn for_host(
            home: &Path,
            exe: &Path,
            overlay: bool,
            state_dir: &Path,
        ) -> io::Result<HomeSetup> {
            HomeSetup::for_host_with(&HostDirs::from_host(home), exe, overlay, state_dir)
        }

        /// Production and hermetic tests resolve a [`HostDirs`] once and pass it here.
        pub fn for_host_with(
            dirs: &HostDirs,
            exe: &Path,
            overlay: bool,
            state_dir: &Path,
        ) -> io::Result<HomeSetup> {
            let home = dirs.home.as_path();
            let facts = HostFacts::from_host_with(dirs, exe);
            let binds = home_allowlist(&facts, overlay);
            let name = git_config_value("user.name");
            let email = git_config_value("user.email");
            let branch = git_config_value("init.defaultBranch");
            let text = render_gitconfig(name.as_deref(), email.as_deref(), branch.as_deref());
            let gitconfig = state_dir.join(GITCONFIG_FILE);
            write_atomic(&gitconfig, text.as_bytes(), 0o600)?;
            let keep_roots = binds
                .iter()
                .filter(|bind| !matches!(bind, HomeBind::Tmpfs { .. }))
                .map(|bind| bind.path().to_owned())
                .collect();
            let dangling = dangling_within(&binds, Some(home), &dirs.claude_roots());
            let hidden = hidden_tools(&facts, &binds);
            Ok(HomeSetup {
                binds,
                gitconfig: Some(gitconfig),
                keep_roots,
                dangling,
                hidden,
            })
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod host_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn dangling_symlinks_reports_links_leaving_the_binds() {
        let root = tempfile::TempDir::new().unwrap();
        let root = root.path().canonicalize().unwrap();
        let skills = root.join(".claude/skills");
        let inside = root.join(".claude/agents");
        let outside = root.join("projects/skill");
        fs::create_dir_all(skills.join("alpha")).unwrap();
        fs::create_dir_all(&inside).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(inside.join("a.md"), "x").unwrap();
        symlink(&outside, skills.join("away")).unwrap();
        symlink(&inside, skills.join("home-link")).unwrap();
        symlink(&outside, skills.join("alpha/nested-away")).unwrap();
        symlink("/nowhere/at/all", skills.join("broken")).unwrap();
        let binds = vec![HomeBind::Ro(skills.clone()), HomeBind::Ro(inside)];
        assert_eq!(
            dangling_symlinks(&binds),
            [skills.join("alpha/nested-away"), skills.join("away")]
        );
        // The same links, with the home set to a directory that holds no target.
        assert!(dangling_within(&binds, Some(Path::new("/elsewhere")), &[]).is_empty());
    }

    #[test]
    fn for_host_writes_a_private_gitconfig_and_names_only_host_entries_as_roots() {
        let root = tempfile::TempDir::new().unwrap();
        let home = root.path().join("home");
        let state = root.path().join("state");
        fs::create_dir_all(home.join(".gsd")).unwrap();
        fs::create_dir_all(home.join(".ssh")).unwrap();
        fs::create_dir_all(&state).unwrap();
        let setup = HomeSetup::for_host_with(
            &HostDirs::resolve(&home, |_| None),
            Path::new("/nonexistent/gsd-meta-manager"),
            true,
            &state,
        )
        .unwrap();
        let gitconfig = setup.gitconfig.clone().unwrap();
        assert_eq!(gitconfig, state.join(GITCONFIG_FILE));
        let mode = fs::metadata(&gitconfig).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // Only the three keys, whatever the host's own git configuration holds.
        let text = fs::read_to_string(&gitconfig).unwrap();
        for line in text.lines() {
            let line = line.trim();
            assert!(
                line.is_empty()
                    || ["[user]", "[init]"].contains(&line)
                    || ["name = ", "email = ", "defaultBranch = "]
                        .iter()
                        .any(|key| line.starts_with(key)),
                "unexpected gitconfig line {line:?}"
            );
        }
        assert!(setup.keep_roots.contains(&home.join(".gsd")));
        assert!(setup
            .keep_roots
            .iter()
            .all(|root| !root.starts_with(home.join(".ssh"))));
        assert!(setup.binds.iter().any(
            |bind| matches!(bind, HomeBind::Tmpfs { path, .. } if path == &home.join(".cache"))
        ));
        assert!(!setup
            .keep_roots
            .iter()
            .any(|root| root == &home.join(".cache")));
    }

    #[test]
    fn two_launches_write_separate_gitconfigs_and_leave_no_temp_file() {
        let root = tempfile::TempDir::new().unwrap();
        let home = root.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let states: Vec<PathBuf> = ["a", "b"]
            .iter()
            .map(|name| {
                let dir = root.path().join(name);
                fs::create_dir_all(&dir).unwrap();
                dir
            })
            .collect();
        let handles: Vec<_> = states
            .iter()
            .flat_map(|state| std::iter::repeat_n(state.clone(), 3))
            .map(|state| {
                let dirs = HostDirs::resolve(&home, |_| None);
                std::thread::spawn(move || {
                    HomeSetup::for_host_with(&dirs, Path::new("/nonexistent/x"), false, &state)
                        .unwrap()
                })
            })
            .collect();
        let setups: Vec<HomeSetup> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(setups[0].gitconfig, Some(states[0].join(GITCONFIG_FILE)));
        assert_eq!(setups[3].gitconfig, Some(states[1].join(GITCONFIG_FILE)));
        for state in &states {
            let names: Vec<String> = fs::read_dir(state)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(names, [GITCONFIG_FILE], "{state:?}");
        }
        // Whatever the interleaving, a reader sees the whole file.
        assert_eq!(
            fs::read(states[0].join(GITCONFIG_FILE)).unwrap(),
            fs::read(states[1].join(GITCONFIG_FILE)).unwrap()
        );
    }

    #[test]
    fn host_facts_resolve_a_home_symlink_back_to_the_known_name() {
        let root = tempfile::TempDir::new().unwrap();
        let real = root.path().canonicalize().unwrap().join("real-home");
        fs::create_dir_all(real.join(".gsd")).unwrap();
        fs::create_dir_all(real.join("bin")).unwrap();
        fs::write(real.join("bin/gsd-meta-manager"), "x").unwrap();
        let link = root.path().canonicalize().unwrap().join("home-link");
        symlink(&real, &link).unwrap();
        let facts = HostFacts::from_host_with(
            &HostDirs::resolve(&link, |_| None),
            &link.join("bin/gsd-meta-manager"),
        );
        assert_eq!(facts.exe, link.join("bin/gsd-meta-manager"));
        assert!(facts.existing.contains(&link.join(".gsd")));
        let got = home_allowlist(&facts, false);
        assert!(got.contains(&HomeBind::Ro(link.join(".gsd"))), "{got:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool whose `PATH` entry is a real directory.
    fn tool(name: &str, hit: &str, real: &str) -> ToolHit {
        ToolHit {
            name: name.to_owned(),
            hit: PathBuf::from(hit),
            real: PathBuf::from(real),
            dir: Path::new(hit).parent().expect("a directory").to_owned(),
        }
    }

    /// [`facts`] with these tools, every candidate existing.
    fn facts_with(tools: Vec<ToolHit>) -> HostFacts {
        let mut f = facts();
        f.tools = tools;
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        f
    }

    /// A typical host, every candidate existing.
    fn facts() -> HostFacts {
        let node = "/home/u/.nvm/versions/node/v24";
        let mut facts = HostFacts {
            home: PathBuf::from("/home/u"),
            dirs: HostDirs::resolve(Path::new("/home/u"), |_| None),
            cargo_home: PathBuf::from("/home/u/.cargo"),
            rustup_home: PathBuf::from("/home/u/.rustup"),
            exe: PathBuf::from("/home/u/.cargo/bin/gsd-meta-manager"),
            tools: vec![
                tool(
                    "claude",
                    "/home/u/.local/bin/claude",
                    "/home/u/.local/share/claude/versions/2.1.310",
                ),
                tool(
                    "node",
                    &format!("{node}/bin/node"),
                    &format!("{node}/bin/node"),
                ),
                tool(
                    "npm",
                    &format!("{node}/bin/npm"),
                    &format!("{node}/lib/node_modules/npm/bin/npm-cli.js"),
                ),
                tool("rtk", "/home/u/.local/bin/rtk", "/home/u/.local/bin/rtk"),
                tool(
                    "cargo",
                    "/home/u/.cargo/bin/cargo",
                    "/home/u/.cargo/bin/rustup",
                ),
                tool("git", "/usr/bin/git", "/usr/bin/git"),
            ],
            existing: BTreeSet::new(),
        };
        facts.existing = candidates(&facts, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        facts
    }

    fn paths(binds: &[HomeBind]) -> Vec<String> {
        binds
            .iter()
            .map(|bind| {
                let tag = match bind {
                    HomeBind::Ro(_) => "ro",
                    HomeBind::Overlay(_) => "overlay",
                    HomeBind::Tmpfs { .. } => "tmpfs",
                    HomeBind::Symlink { .. } => "symlink",
                };
                format!("{tag} {}", bind.path().display())
            })
            .collect()
    }

    #[test]
    fn the_golden_allowlist_with_overlay() {
        let got = paths(&home_allowlist(&facts(), true));
        // Pinned literally so a rule change shows as a diff of this list.
        let want = [
            "tmpfs /home/u/.cache",
            "ro /home/u/.gsd",
            "ro /home/u/.gsd-capabilities.json",
            "ro /home/u/.rustup",
            "ro /home/u/.cargo/bin",
            "ro /home/u/.cargo/config",
            "ro /home/u/.cargo/config.toml",
            "ro /home/u/.cargo/env",
            "overlay /home/u/.cargo/git",
            "overlay /home/u/.cargo/registry",
            "ro /home/u/.claude/.gsd-profile",
            "ro /home/u/.claude/agents",
            "ro /home/u/.claude/commands",
            "ro /home/u/.claude/get-shit-done",
            "ro /home/u/.claude/gsd-core",
            "ro /home/u/.claude/hooks",
            "ro /home/u/.claude/scripts",
            "ro /home/u/.claude/skills",
            "ro /home/u/.config/rtk",
            "symlink /home/u/.local/bin/claude",
            "ro /home/u/.local/bin/rtk",
            "ro /home/u/.local/share/claude",
            "tmpfs /home/u/.local/share/rtk",
            "ro /home/u/.nvm/versions/node/v24",
        ];
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(got, want);
        assert!(!got.iter().any(|e| e == "ro /home/u/.cargo"));
        assert!(!got.iter().any(|e| e == "ro /home/u/.local"));
        assert!(!got.iter().any(|e| e.contains("/usr/bin")));
    }

    #[test]
    fn a_symlinked_tool_stays_a_symlink_when_its_target_is_shown() {
        let npm = "/home/u/.npm-global/lib/node_modules/npm/bin/npm-cli.js";
        let f = facts_with(vec![
            tool("npm", "/home/u/.npm-global/bin/npm", npm),
            tool("git", "/home/u/links/git", "/usr/bin/git"),
            // No link, a target nothing shows, a target a tmpfs hides, one in a
            // credential directory: the file itself is bound.
            tool("rtk", "/home/u/.local/bin/rtk", "/home/u/.local/bin/rtk"),
            tool("node", "/home/u/links/node", "/home/u/src/node/out/node"),
            tool("claude", "/home/u/links/claude", "/tmp/claude/claude"),
            tool("cargo", "/home/u/links/cargo", "/home/u/.ssh/cargo"),
        ]);
        let got = home_allowlist(&f, true);
        for (hit, target) in [
            ("/home/u/.npm-global/bin/npm", npm),
            ("/home/u/links/git", "/usr/bin/git"),
        ] {
            assert!(
                got.contains(&HomeBind::Symlink {
                    target: PathBuf::from(target),
                    path: PathBuf::from(hit),
                }),
                "{hit}: {got:?}"
            );
        }
        for hit in [
            "/home/u/.local/bin/rtk",
            "/home/u/links/node",
            "/home/u/links/claude",
            "/home/u/links/cargo",
        ] {
            assert!(
                got.contains(&HomeBind::Ro(PathBuf::from(hit))),
                "{hit}: {got:?}"
            );
        }
        assert!(got.contains(&HomeBind::Ro(PathBuf::from(
            "/home/u/.npm-global/lib/node_modules/npm"
        ))));
    }

    /// A tool found through a per-shell directory below the runtime directory, which is
    /// a link to `installation`.
    fn per_shell(name: &str, real: &str, dir: &str) -> ToolHit {
        ToolHit {
            dir: PathBuf::from(dir),
            ..tool(name, &format!("/run/user/1000/shells/1/bin/{name}"), real)
        }
    }

    fn setup_for(f: &HostFacts) -> HomeSetup {
        HomeSetup {
            hidden: hidden_tools(f, &home_allowlist(f, true)),
            ..HomeSetup::default()
        }
    }

    #[test]
    fn child_path_adds_the_real_directory_of_a_hidden_tool_once() {
        let root = "/home/u/.local/share/fnm/v24/installation";
        let bin = format!("{root}/bin");
        let f = facts_with(vec![
            per_shell("node", &format!("{bin}/node"), &bin),
            per_shell(
                "npm",
                &format!("{root}/lib/node_modules/npm/bin/npm-cli.js"),
                &bin,
            ),
            tool("git", "/usr/bin/git", "/usr/bin/git"),
        ]);
        let setup = setup_for(&f);
        assert_eq!(setup.hidden_notice(), None, "{:?}", setup.hidden);
        assert_eq!(
            setup.child_path(
                Path::new("/cfg/bin"),
                Some(OsStr::new("/a:/run/user/1000/shells/1/bin:/usr/bin"))
            ),
            OsString::from(format!(
                "/cfg/bin:/a:/run/user/1000/shells/1/bin:{bin}:/usr/bin"
            ))
        );
    }

    #[test]
    fn a_hidden_tool_whose_directory_is_not_shown_is_named() {
        let mut f = facts_with(vec![
            tool("rtk", "/tmp/tools/rtk", "/tmp/tools/rtk"),
            per_shell("node", "/home/u/src/node/node", "/home/u/src/node"),
            per_shell("git", "/usr/bin/git", "/usr/bin"),
        ]);
        let setup = setup_for(&f);
        assert_eq!(setup.hidden.lost, ["rtk", "node"]);
        assert_eq!(
            setup.hidden.reachable,
            [(
                PathBuf::from("/run/user/1000/shells/1/bin"),
                PathBuf::from("/usr/bin")
            )]
        );
        assert!(setup
            .hidden_notice()
            .is_some_and(|line| line.ends_with(": rtk, node")));
        // A runtime directory elsewhere hides what is below it too.
        f.dirs.runtime_dir = Some(PathBuf::from("/srv/rt"));
        f.tools = vec![tool("rtk", "/srv/rt/bin/rtk", "/srv/rt/bin/rtk")];
        assert_eq!(setup_for(&f).hidden.lost, ["rtk"]);
    }

    #[test]
    fn child_path_is_the_plain_host_path_without_hidden_tools() {
        let setup = setup_for(&facts());
        assert_eq!(setup.hidden, HiddenTools::default());
        let bin = Path::new("/cfg/bin");
        assert_eq!(
            setup.child_path(bin, Some(OsStr::new("/a::/b/:/a"))),
            "/cfg/bin:/a::/b/:/a"
        );
        assert_eq!(setup.child_path(bin, None), "/cfg/bin");
    }

    #[test]
    fn a_symlink_entry_is_no_root_for_the_dangling_check() {
        let link = HomeBind::Symlink {
            target: PathBuf::from("/usr/bin/git"),
            path: PathBuf::from("/home/u/bin/git"),
        };
        assert!(!link.shows_host());
        assert_eq!(link.path(), Path::new("/home/u/bin/git"));
    }

    #[test]
    fn without_overlay_the_build_caches_are_read_only() {
        let got = paths(&home_allowlist(&facts(), false));
        assert!(got.contains(&"ro /home/u/.cargo/registry".to_owned()));
        assert!(got.contains(&"ro /home/u/.cargo/git".to_owned()));
        assert!(!got.iter().any(|e| e.starts_with("overlay")));
    }

    #[test]
    fn an_install_root_is_the_grandparent_of_a_bin_or_versions_parent() {
        let f = facts();
        assert_eq!(
            install_root(
                Path::new("/home/u/.local/share/claude/versions/2.1.310"),
                &f
            ),
            Some(PathBuf::from("/home/u/.local/share/claude"))
        );
        assert_eq!(
            install_root(Path::new("/home/u/.nvm/versions/node/v24/bin/node"), &f),
            Some(PathBuf::from("/home/u/.nvm/versions/node/v24"))
        );
        // Any other parent is not known to hold only this product.
        assert_eq!(
            install_root(Path::new("/home/u/tools/x/launcher"), &f),
            None
        );
    }

    #[test]
    fn a_binary_in_an_arbitrary_directory_binds_only_the_file() {
        // `~/Downloads/node` must not expose the rest of `~/Downloads`.
        let mut f = facts();
        f.tools = vec![tool(
            "node",
            "/home/u/Downloads/node",
            "/home/u/Downloads/node",
        )];
        f.exe = PathBuf::from("/home/u/tools/x/gsd-meta-manager");
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        let got = paths(&home_allowlist(&f, true));
        for file in ["/home/u/Downloads/node", "/home/u/tools/x/gsd-meta-manager"] {
            assert!(got.contains(&format!("ro {file}")), "{got:?}");
        }
        for dir in ["/home/u/Downloads", "/home/u/tools/x", "/home/u/tools"] {
            assert!(!got.contains(&format!("ro {dir}")), "{got:?}");
        }
    }

    #[test]
    fn a_shared_directory_is_never_an_install_root() {
        let f = facts();
        for real in [
            "/home/u/.local/bin/rtk",
            "/home/u/.local/share/foo",
            "/home/u/.config/foo",
            "/home/u/.cache/foo",
            "/home/u/.cargo/bin/rustup",
            "/home/u/tool",
            "/usr/bin/git",
            "/home/u/.claude/foo",
            "/home/u/.ssh/bin/tool",
            "/home/u/.config/gh/tool",
        ] {
            assert_eq!(install_root(Path::new(real), &f), None, "{real}");
        }
    }

    #[test]
    fn no_allowlist_entry_overlaps_a_mask_dir() {
        let hostile_tools = |mut hostile: HostFacts| {
            hostile.tools.push(tool(
                "evil",
                "/home/u/.ssh/bin/evil",
                "/home/u/.ssh/bin/evil",
            ));
            hostile.tools.push(tool(
                "gh",
                "/home/u/.config/gh/bin/gh",
                "/home/u/.config/gh/bin/gh",
            ));
            hostile.tools.push(tool(
                "gh2",
                "/home/u/cfg/gh/bin/gh",
                "/home/u/cfg/gh/bin/gh",
            ));
            hostile.exe = PathBuf::from("/home/u/.aws/gsd-meta-manager");
            hostile.existing = candidates(&hostile, true)
                .iter()
                .map(|bind| bind.path().to_owned())
                .collect();
            hostile
        };
        let relocated = relocated_facts(&[
            ("XDG_CONFIG_HOME", "/home/u/cfg"),
            ("XDG_DATA_HOME", "/home/u/data"),
            ("CLAUDE_CONFIG_DIR", "/home/u/profiles/work"),
        ]);
        let gsd_in_cfg = [
            relocated_facts(&[
                ("XDG_CONFIG_HOME", "/home/u/cfg"),
                ("GSD_HOME", "/home/u/cfg/gh"),
            ]),
            relocated_facts(&[("XDG_CONFIG_HOME", "/x/cfg"), ("GSD_HOME", "/x/cfg/gh")]),
        ];
        for facts in [
            facts(),
            hostile_tools(facts()),
            relocated.clone(),
            hostile_tools(relocated),
        ]
        .into_iter()
        .chain(gsd_in_cfg)
        {
            for overlay in [true, false] {
                for bind in home_allowlist(&facts, overlay) {
                    for mask in facts.dirs.credential_dirs() {
                        assert!(
                            !bind.path().starts_with(&mask) && !mask.starts_with(bind.path()),
                            "{bind:?} overlaps the credential directory {}",
                            mask.display()
                        );
                    }
                }
            }
        }
    }

    /// [`facts`] with the host directories resolved from `env`, every candidate existing.
    fn relocated_facts(env: &[(&str, &str)]) -> HostFacts {
        let mut f = facts();
        f.dirs = HostDirs::resolve(Path::new("/home/u"), |name| {
            env.iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| std::ffi::OsString::from(v))
        });
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        f
    }

    #[test]
    fn a_claude_root_under_home_binds_the_gsd_entries_of_both_roots() {
        let f = relocated_facts(&[("CLAUDE_CONFIG_DIR", "/home/u/profiles/work")]);
        let got = paths(&home_allowlist(&f, true));
        for rel in CLAUDE_RO_REL {
            for root in ["/home/u/.claude", "/home/u/profiles/work"] {
                assert!(
                    got.contains(&format!("ro {root}/{rel}")),
                    "{root}/{rel}: {got:?}"
                );
            }
        }
        assert!(!got.iter().any(|e| e.starts_with("tmpfs /home/u/profiles")));
    }

    #[test]
    fn a_gsd_home_under_home_binds_the_store_of_both_homes() {
        let f = relocated_facts(&[("GSD_HOME", "/home/u/gsd")]);
        let got = paths(&home_allowlist(&f, true));
        for want in [
            "ro /home/u/gsd/.gsd",
            "ro /home/u/gsd/.gsd-capabilities.json",
            "ro /home/u/.gsd",
            "ro /home/u/.gsd-capabilities.json",
        ] {
            assert!(got.contains(&want.to_owned()), "{want}: {got:?}");
        }
    }

    #[test]
    fn a_gsd_home_outside_home_is_rebound_without_a_tmpfs() {
        for root in ["/srv/gsd", "/tmp/gsd"] {
            let f = relocated_facts(&[("GSD_HOME", root)]);
            let got = paths(&home_allowlist(&f, true));
            for rel in GSD_RO_REL {
                let want = format!("ro {root}/{rel}");
                assert!(got.contains(&want), "{want}: {got:?}");
            }
            assert!(
                !got.iter().any(|e| e.starts_with(&format!("tmpfs {root}"))),
                "{got:?}"
            );
            assert!(got.contains(&"ro /home/u/.gsd".to_owned()), "{got:?}");
            // Named only when it exists.
            let mut absent = f.clone();
            absent.existing.remove(Path::new(&format!("{root}/.gsd")));
            let got = paths(&home_allowlist(&absent, true));
            assert!(!got.contains(&format!("ro {root}/.gsd")), "{got:?}");
            assert!(
                got.contains(&format!("ro {root}/.gsd-capabilities.json")),
                "{got:?}"
            );
        }
    }

    #[test]
    fn a_relative_or_degenerate_gsd_home_never_gets_a_tmpfs() {
        let plain = home_allowlist(&facts(), true);
        for value in ["", "rel/dir", "~/x"] {
            let f = relocated_facts(&[("GSD_HOME", value)]);
            assert_eq!(home_allowlist(&f, true), plain, "{value:?}");
        }
        for root in ["/", "/home", "/home/u/.cargo/bin"] {
            let f = relocated_facts(&[("GSD_HOME", root)]);
            for bind in home_allowlist(&f, true) {
                if let HomeBind::Tmpfs { path, .. } = &bind {
                    assert!(
                        path.starts_with("/home/u") && !f.dirs.gsd_homes().contains(path),
                        "{root}: {bind:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_relocated_gsd_home_is_never_an_install_root() {
        let mut f = relocated_facts(&[("GSD_HOME", "/home/u/gsd")]);
        f.tools = vec![tool("x", "/home/u/gsd/bin/x", "/home/u/gsd/bin/x")];
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        assert_eq!(install_root(Path::new("/home/u/gsd/bin/x"), &f), None);
        let got = paths(&home_allowlist(&f, true));
        assert!(got.contains(&"ro /home/u/gsd/bin/x".to_owned()), "{got:?}");
        assert!(!got.contains(&"ro /home/u/gsd".to_owned()), "{got:?}");
    }

    #[test]
    fn a_relocated_claude_root_is_never_an_install_root() {
        let mut f = relocated_facts(&[("CLAUDE_CONFIG_DIR", "/home/u/profiles/work")]);
        f.tools = vec![tool(
            "x",
            "/home/u/profiles/work/bin/x",
            "/home/u/profiles/work/bin/x",
        )];
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        assert_eq!(
            install_root(Path::new("/home/u/profiles/work/bin/x"), &f),
            None
        );
        let got = paths(&home_allowlist(&f, true));
        assert!(
            got.contains(&"ro /home/u/profiles/work/bin/x".to_owned()),
            "{got:?}"
        );
        assert!(
            !got.contains(&"ro /home/u/profiles/work".to_owned()),
            "{got:?}"
        );
    }

    #[test]
    fn a_claude_root_outside_home_is_an_empty_tmpfs_with_its_gsd_entries_rebound() {
        let f = relocated_facts(&[("CLAUDE_CONFIG_DIR", "/srv/profiles/work")]);
        let got = paths(&home_allowlist(&f, true));
        let tmpfs = got
            .iter()
            .position(|e| e == "tmpfs /srv/profiles/work")
            .unwrap_or_else(|| panic!("no tmpfs over the profile: {got:?}"));
        let agents = got
            .iter()
            .position(|e| e == "ro /srv/profiles/work/agents")
            .unwrap_or_else(|| panic!("agents not re-bound: {got:?}"));
        assert!(tmpfs < agents, "the tmpfs precedes its re-binds: {got:?}");
        assert!(got.contains(&"ro /srv/profiles/work/hooks".to_owned()));
        // The default root is still bound.
        assert!(got.contains(&"ro /home/u/.claude/hooks".to_owned()));
        assert!(f
            .dirs
            .claude_roots()
            .iter()
            .all(|root| !root.starts_with("/home/u/.ssh")));
        // The tmpfs is named only when the root exists.
        let mut absent = f.clone();
        absent.existing.remove(Path::new("/srv/profiles/work"));
        let got = paths(&home_allowlist(&absent, true));
        assert!(
            !got.contains(&"tmpfs /srv/profiles/work".to_owned()),
            "{got:?}"
        );
    }

    #[test]
    fn a_claude_root_under_tmp_is_rebound_without_a_tmpfs() {
        let f = relocated_facts(&[("CLAUDE_CONFIG_DIR", "/tmp/profile")]);
        let got = paths(&home_allowlist(&f, true));
        assert!(
            got.contains(&"ro /tmp/profile/agents".to_owned()),
            "{got:?}"
        );
        assert!(!got.iter().any(|e| e.starts_with("tmpfs /tmp")), "{got:?}");
    }

    #[test]
    fn a_degenerate_claude_root_never_gets_a_tmpfs() {
        // `/`, an ancestor of `$HOME` and an ancestor of a tool or the binary.
        for root in ["/", "/home", "/home/u/.cargo/bin", "/home/u/.nvm/versions"] {
            let f = relocated_facts(&[("CLAUDE_CONFIG_DIR", root)]);
            for bind in home_allowlist(&f, true) {
                if let HomeBind::Tmpfs { path, .. } = &bind {
                    assert!(
                        path.starts_with("/home/u") && !f.dirs.claude_roots().contains(path),
                        "{root}: {bind:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_relocated_xdg_config_home_under_home_is_refused_and_masked() {
        let f = relocated_facts(&[("XDG_CONFIG_HOME", "/home/u/cfg")]);
        let got = paths(&home_allowlist(&f, true));
        assert!(got.contains(&"ro /home/u/cfg/rtk".to_owned()), "{got:?}");
        assert!(
            got.contains(&"ro /home/u/.config/rtk".to_owned()),
            "{got:?}"
        );
        // The whole directory is never an install root, and its gh store is a mask dir.
        assert_eq!(
            install_root(Path::new("/home/u/cfg/bin/x"), &f),
            None,
            "XDG_CONFIG_HOME is a refused root"
        );
        assert!(touches_mask_dir(Path::new("/home/u/cfg/gh/hosts.yml"), &f));
        assert!(touches_mask_dir(Path::new("/home/u/cfg"), &f));
        assert!(!touches_mask_dir(Path::new("/home/u/cfg/rtk"), &f));
    }

    #[test]
    fn a_relocated_cache_and_rtk_data_dir_get_a_per_run_tmpfs_next_to_the_defaults() {
        let f = relocated_facts(&[
            ("XDG_CACHE_HOME", "/home/u/xcache"),
            ("XDG_DATA_HOME", "/home/u/xdata"),
        ]);
        let got = paths(&home_allowlist(&f, true));
        for want in [
            "tmpfs /home/u/.cache",
            "tmpfs /home/u/.local/share/rtk",
            "tmpfs /home/u/xcache",
            "tmpfs /home/u/xdata/rtk",
        ] {
            assert!(got.contains(&want.to_owned()), "{want}: {got:?}");
        }
        // Outside `$HOME` a relocated cache is a tmpfs only when it exists.
        let mut outside = relocated_facts(&[("XDG_CACHE_HOME", "/srv/cache")]);
        outside.existing.remove(Path::new("/srv/cache"));
        assert!(!paths(&home_allowlist(&outside, true)).contains(&"tmpfs /srv/cache".to_owned()));
        outside.existing.insert(PathBuf::from("/srv/cache"));
        assert!(paths(&home_allowlist(&outside, true)).contains(&"tmpfs /srv/cache".to_owned()));
        // And is never an install root.
        assert_eq!(install_root(Path::new("/home/u/xcache/bin/x"), &f), None);
    }

    #[test]
    fn a_tool_outside_home_adds_no_entry() {
        let mut f = facts();
        f.tools = vec![tool("git", "/usr/bin/git", "/usr/bin/git")];
        f.exe = PathBuf::from("/usr/local/bin/gsd-meta-manager");
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        for bind in home_allowlist(&f, true) {
            assert!(
                matches!(bind, HomeBind::Tmpfs { .. })
                    || !bind.path().to_string_lossy().contains("/usr/"),
                "{bind:?}"
            );
        }
    }

    #[test]
    fn only_existing_paths_are_named_and_the_tmpfs_entries_always() {
        let mut f = facts();
        f.existing.clear();
        assert_eq!(
            paths(&home_allowlist(&f, true)),
            ["tmpfs /home/u/.cache", "tmpfs /home/u/.local/share/rtk"]
        );
    }

    #[test]
    fn an_exe_outside_a_bin_layout_binds_only_the_file() {
        let mut f = facts();
        f.tools.clear();
        f.exe = PathBuf::from("/home/u/.local/gsd-meta-manager");
        f.existing = candidates(&f, true)
            .iter()
            .map(|bind| bind.path().to_owned())
            .collect();
        let got = paths(&home_allowlist(&f, true));
        assert!(got.contains(&"ro /home/u/.local/gsd-meta-manager".to_owned()));
        assert!(!got.contains(&"ro /home/u/.local".to_owned()));
    }

    #[test]
    fn an_exe_in_a_shared_bin_directory_binds_only_the_file() {
        for dir in ["/home/u/.local/bin", "/home/u/bin"] {
            let mut f = facts();
            f.tools.clear();
            f.exe = PathBuf::from(format!("{dir}/gsd-meta-manager"));
            f.existing = candidates(&f, true)
                .iter()
                .map(|bind| bind.path().to_owned())
                .collect();
            let got = paths(&home_allowlist(&f, true));
            assert!(
                got.contains(&format!("ro {dir}/gsd-meta-manager")),
                "{got:?}"
            );
            assert!(!got.contains(&format!("ro {dir}")), "{got:?}");
        }
    }

    #[test]
    fn the_gitconfig_has_the_three_keys_and_escapes_values() {
        assert_eq!(
            render_gitconfig(Some("Ann \"A\" B\\C"), Some("a@b.c"), Some("main")),
            "[user]\n\tname = \"Ann \\\"A\\\" B\\\\C\"\n\temail = \"a@b.c\"\n[init]\n\tdefaultBranch = \"main\"\n"
        );
        assert_eq!(render_gitconfig(None, None, None), "");
        assert_eq!(
            render_gitconfig(None, Some("a@b.c"), None),
            "[user]\n\temail = \"a@b.c\"\n"
        );
    }

    #[test]
    fn a_value_with_a_line_break_is_dropped() {
        let text = render_gitconfig(
            Some("x\n[core]\n\tfsmonitor = evil"),
            Some("a@b.c"),
            Some("m\rain"),
        );
        assert_eq!(text, "[user]\n\temail = \"a@b.c\"\n");
        assert!(!text.contains("fsmonitor"));
    }

    #[test]
    fn the_dangling_notice_lists_ten_names_and_a_count() {
        let home = Path::new("/home/u");
        let setup = HomeSetup {
            dangling: (0..12)
                .map(|n| PathBuf::from(format!("/home/u/.claude/skills/s{n:02}")))
                .collect(),
            ..HomeSetup::default()
        };
        let line = setup.dangling_notice(home).unwrap();
        assert!(line.starts_with("driver launch: 12 entries dangle inside the sandbox"));
        assert!(line.contains("~/.claude/skills/s09"));
        assert!(!line.contains("s10"));
        assert!(line.ends_with(", and 2 more"));
        assert_eq!(HomeSetup::default().dangling_notice(home), None);
    }
}
