//! Pure argv builders for `systemd-run`, `bwrap` and `claude`: host facts are parameters, so they
//! are golden-tested without bwrap or user systemd.
//! Profile: read-only host root, writable project and per-run config dir, tmpfs `$HOME`, `/etc` and
//! `/run`, no host network but the egress socket, sibling runs hidden, lock files masked.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::state_reader::driver_frontmatter::DRIVER_RUNS_REL;

use super::home::{HomeBind, HomeSetup, HOME_TMPFS_SIZE};
use super::host_dirs::{placement, HostDirs, Placement};

pub const SCOPE_PREFIX: &str = "gsdmm-driver";

/// Fixed: the sandbox's network namespace is private, so nothing else can hold the port.
pub const BRIDGE_PORT: u16 = 3128;

/// Accepted by Claude Code, worth nothing upstream; the egress server replaces whatever credential
/// arrives.
pub const DUMMY_OAUTH_TOKEN: &str = "sk-ant-oat01-DUMMY-placeholder-not-a-real-token";

/// Keeps the host's name from leaking.
pub const SANDBOX_HOSTNAME: &str = "gsdmm-sandbox";

/// Removed from the child before the launcher sets its own: the launching Claude Code's session
/// identity and every credential channel the host exposes.
pub const STRIP_ENV: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_PID",
    "SSH_AUTH_SOCK",
    "GH_TOKEN",
    "GITHUB_TOKEN",
    "CLAUDE_CONFIG_DIR",
    "ANTHROPIC_API_KEY",
    "CLAUDE_ENV_FILE",
];

/// `ANTHROPIC_AUTH_TOKEN` outranks `CLAUDE_CODE_OAUTH_TOKEN`, so a host value would silently
/// replace the run token.
pub const EXTRA_STRIP_ENV: &[&str] = &["ANTHROPIC_AUTH_TOKEN"];

/// Variables that name a credential or a program that fetches one.
pub const MORE_STRIP_ENV: &[&str] = &[
    "GIT_ASKPASS",
    "SSH_ASKPASS",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "KUBECONFIG",
    "DOCKER_CONFIG",
    "DOCKER_AUTH_CONFIG",
    "NETRC",
    "GNUPGHOME",
    "NPM_CONFIG_USERCONFIG",
    "PIP_INDEX_URL",
    "PIP_EXTRA_INDEX_URL",
    "DBUS_SESSION_BUS_ADDRESS",
];

pub const STRIP_ENV_PREFIXES: &[&str] = &[
    "AWS_",
    "AZURE_",
    "ARM_",
    "GOOGLE_",
    "GCP_",
    "GCLOUD_",
    "CLOUDSDK_",
    "GH_",
    "GITHUB_",
    "GITLAB_",
    "GLAB_",
    "CI_JOB_",
];

/// Anything named like a secret.
pub const STRIP_ENV_SUFFIXES: &[&str] = &[
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_PASSWD",
    "_PASSPHRASE",
    "_API_KEY",
    "_APIKEY",
    "_SECRET_KEY",
    "_ACCESS_KEY",
    "_PRIVATE_KEY",
    "_CREDENTIALS",
    "_CREDS",
];

/// Deliberately a denylist: the driver needs a long tail of ordinary variables (host
/// `HTTP(S)_PROXY` included, for degraded runs). [`child_env`] applies the launcher's own values
/// after it.
pub fn is_stripped_env(key: &std::ffi::OsStr) -> bool {
    let Some(name) = key.to_str() else {
        // A non-UTF-8 name matches no family; it is not a credential convention.
        return false;
    };
    let upper = name.to_ascii_uppercase();
    STRIP_ENV
        .iter()
        .chain(EXTRA_STRIP_ENV)
        .chain(MORE_STRIP_ENV)
        .chain(ROUTING_STRIP_ENV)
        .any(|exact| name == *exact)
        || STRIP_ENV_PREFIXES.iter().any(|p| upper.starts_with(p))
        || STRIP_ENV_SUFFIXES.iter().any(|x| upper.ends_with(x))
}

/// Stripped in both postures: the launching `TMUX`, an `ALL_PROXY` that would bypass the bridge,
/// provider switches, extra headers and a host `ANTHROPIC_BASE_URL`.
pub const ROUTING_STRIP_ENV: &[&str] = &[
    "TMUX",
    "TMUX_PANE",
    "ALL_PROXY",
    "all_proxy",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_BASE_URL",
];

/// Set in both postures: no telemetry, auto-update or other non-essential traffic, claude.ai MCP
/// connectors off.
pub fn common_env_sets() -> Vec<(&'static str, OsString)> {
    vec![
        ("DISABLE_TELEMETRY", os("1")),
        ("DISABLE_ERROR_REPORTING", os("1")),
        ("DISABLE_AUTOUPDATER", os("1")),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", os("1")),
        ("ENABLE_CLAUDEAI_MCP_SERVERS", os("false")),
    ]
}

/// Not in the argv (the `$HOME` tmpfs hides them): `no_allowlist_entry_overlaps_a_mask_dir` checks
/// that no allowlist entry equals, contains or lies inside one.
pub const TMPFS_MASK_DIRS: &[&str] = &[
    ".ssh",
    ".gnupg",
    ".config/gh",
    ".aws",
    ".docker",
    ".kube",
    ".azure",
    ".config/gcloud",
    ".config/glab-cli",
    ".local/share/keyrings",
    ".terraform.d",
];

/// Second layer over allowlisted read-only binds: git credential stores (a push from inside must
/// find none), package-registry and launcher-token files (an allowed egress host could receive
/// them).
pub const NULL_MASK_FILES: &[&str] = &[
    ".claude/.credentials.json",
    ".claude.json",
    ".git-credentials",
    ".config/git/credentials",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".vault-token",
    ".config/gsd-meta-manager/driver-oauth-token",
];

/// Bound onto themselves so the driver cannot rename them away (`EBUSY`) and swap in its own.
pub const GUARD_SELF_DIRS: &[&str] = &[".git", ".claude"];

/// Bound read-only; the flag says directory. An absent path gets no bind (no placeholders in the
/// operator's project): detection covers it.
pub const GUARD_RO_REL: &[(&str, bool)] = &[
    (".git/config", false),
    (".git/hooks", true),
    (".claude/settings.json", false),
    (".claude/settings.local.json", false),
    (".claude/hooks", true),
    (".claude/agents", true),
    (".claude/commands", true),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardBind {
    /// `--bind p p`: the directory stays writable but cannot be renamed or replaced.
    SelfBind(PathBuf),
    /// `--ro-bind p p`: the file or directory is unwritable.
    Ro(PathBuf),
}

/// Existing paths only, each self-bind before its children. A `.git` file (worktree) or a symlinked
/// `.git` or `.claude` gets none: binding through a link binds the target.
pub fn guard_binds_for(project: &Path) -> Vec<GuardBind> {
    let is_real_dir = |p: &Path| {
        std::fs::symlink_metadata(p)
            .map(|m| m.file_type().is_dir())
            .unwrap_or(false)
    };
    let mut binds = Vec::new();
    for dir in GUARD_SELF_DIRS {
        let root = project.join(dir);
        if !is_real_dir(&root) {
            continue;
        }
        binds.push(GuardBind::SelfBind(root));
        for (rel, is_dir) in GUARD_RO_REL {
            if !rel.starts_with(&format!("{dir}/")) {
                continue;
            }
            let path = project.join(rel);
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let kind = meta.file_type();
            // Regular files and directories only: a symlink is detection-only.
            if (*is_dir && kind.is_dir()) || (!*is_dir && kind.is_file()) {
                binds.push(GuardBind::Ro(path));
            }
        }
    }
    binds
}

/// `gsdmm-driver-<run-id>-<hash8>-<n>`; systemd appends `.scope`. `hash8` (of the canonical run
/// dir) keeps two projects with one run id apart.
pub fn scope_unit_name(run_id: &str, hash8: &str, launch_n: u32) -> String {
    format!("{SCOPE_PREFIX}-{run_id}-{hash8}-{launch_n}")
}

/// All canonical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPaths {
    /// The driven checkout: read-write inside.
    pub project: PathBuf,
    /// `<project>/.planning/meta-manager/drivers/<run-id>`: read-only inside, its
    /// siblings hidden.
    pub run_dir: PathBuf,
    /// The per-run `CLAUDE_CONFIG_DIR`: read-write inside.
    pub config_dir: PathBuf,
    /// The run's driverctl socket: re-bound inside the runtime-dir tmpfs.
    pub socket: PathBuf,
    /// The run's egress socket ([`crate::launcher::egress::socket_path_for`]): re-bound
    /// next to the driverctl socket, the bridge's only way out.
    pub egress_socket: PathBuf,
}

/// One host `/etc` entry re-created inside the sandbox's tmpfs `/etc` (D-12).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EtcEntry {
    /// A file or directory: bound read-only at its own path.
    Bind(PathBuf),
    /// A symlink, re-created as a symlink with the same target.
    Symlink { target: PathBuf, path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxSpec {
    /// The user's home directory the masks are relative to.
    pub home: PathBuf,
    pub paths: LaunchPaths,
    /// Emitted right after the project bind.
    pub guard_binds: Vec<GuardBind>,
    /// Re-bound over the tmpfs `$HOME`, parents first.
    pub home_binds: Vec<HomeBind>,
    /// Bound read-only at `<home>/.gitconfig`.
    pub gitconfig: Option<PathBuf>,
    /// Each exists on the host inside a read-only entry of [`home_binds`](Self::home_binds).
    pub null_masks: Vec<PathBuf>,
    /// Replaced by an empty tmpfs with only [`LaunchPaths::socket`] re-bound; `None` leaves it
    /// unmasked.
    pub runtime_dir: Option<PathBuf>,
    /// Sorted by name, without the host's `claude-code`.
    pub etc_entries: Vec<EtcEntry>,
}

/// Sorted by name, without `claude-code` (the managed dir takes its place); empty when `/etc` is
/// unreadable.
pub fn etc_entries_in(etc: &Path) -> Vec<EtcEntry> {
    let Ok(entries) = std::fs::read_dir(etc) else {
        return Vec::new();
    };
    let mut named: Vec<(OsString, EtcEntry)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name() != "claude-code")
        .map(|entry| {
            let path = entry.path();
            let kind = match std::fs::read_link(&path) {
                Ok(target) => EtcEntry::Symlink {
                    target,
                    path: path.clone(),
                },
                Err(_) => EtcEntry::Bind(path),
            };
            (entry.file_name(), kind)
        })
        .collect();
    named.sort_by(|a, b| a.0.cmp(&b.0));
    named.into_iter().map(|(_, entry)| entry).collect()
}

impl SandboxSpec {
    /// The impure entry: resolves the directories from the process environment.
    pub fn from_host(paths: LaunchPaths, home: &Path, setup: &HomeSetup) -> Self {
        SandboxSpec::from_host_with(paths, &HostDirs::from_host(home), setup)
    }

    /// Reads the file system. Also masks a Claude root's credential files outside `$HOME` and
    /// `/tmp`: no bind covers them, but the read-only `/` would show them.
    pub fn from_host_with(paths: LaunchPaths, dirs: &HostDirs, setup: &HomeSetup) -> Self {
        let ro_entries: Vec<&Path> = setup
            .binds
            .iter()
            .filter_map(|bind| match bind {
                HomeBind::Ro(path) => Some(path.as_path()),
                _ => None,
            })
            .collect();
        let in_a_bind = |path: &Path| ro_entries.iter().any(|root| path.starts_with(root));
        let claude_files = dirs.claude_credential_files();
        let outside_home_and_tmp = |path: &Path| {
            matches!(
                placement(path, &dirs.home, &[]),
                Placement::Maskable | Placement::Unmaskable
            )
        };
        let null_masks: Vec<PathBuf> = dirs
            .credential_files()
            .into_iter()
            .filter(|p| {
                p.exists()
                    && (in_a_bind(p) || (claude_files.contains(p) && outside_home_and_tmp(p)))
            })
            .collect();
        let guard_binds = guard_binds_for(&paths.project);
        SandboxSpec {
            home: dirs.home.clone(),
            paths,
            guard_binds,
            home_binds: setup.binds.clone(),
            gitconfig: setup.gitconfig.clone(),
            null_masks,
            runtime_dir: dirs.runtime_dir.clone(),
            etc_entries: etc_entries_in(Path::new("/etc")),
        }
    }
}

fn os(s: &str) -> OsString {
    OsString::from(s)
}

/// Allowlist binds, gitconfig, then credential masks. A symlink under the project is left out: the
/// project bind shows it, and bwrap aborts on an existing link.
fn push_home_entries(argv: &mut Vec<OsString>, spec: &SandboxSpec, select: impl Fn(&Path) -> bool) {
    for entry in spec.home_binds.iter().filter(|entry| select(entry.path())) {
        match entry {
            HomeBind::Ro(path) => {
                argv.push(os("--ro-bind"));
                argv.push(path.as_os_str().to_owned());
                argv.push(path.as_os_str().to_owned());
            }
            // The upper layer is in RAM: what is planted here never reaches the host.
            HomeBind::Overlay(path) => {
                argv.push(os("--overlay-src"));
                argv.push(path.as_os_str().to_owned());
                argv.push(os("--tmp-overlay"));
                argv.push(path.as_os_str().to_owned());
            }
            HomeBind::Tmpfs { path, size } => {
                argv.push(os("--size"));
                argv.push(OsString::from(size.to_string()));
                argv.push(os("--tmpfs"));
                argv.push(path.as_os_str().to_owned());
            }
            HomeBind::Symlink { target, path } => {
                if !path.starts_with(&spec.paths.project) {
                    argv.push(os("--symlink"));
                    argv.push(target.as_os_str().to_owned());
                    argv.push(path.as_os_str().to_owned());
                }
            }
        }
    }
    // Never the host's.
    if let Some(gitconfig) = &spec.gitconfig {
        let target = spec.home.join(".gitconfig");
        if select(&target) {
            argv.push(os("--ro-bind"));
            argv.push(gitconfig.as_os_str().to_owned());
            argv.push(target.into_os_string());
        }
    }
    for file in spec.null_masks.iter().filter(|file| select(file)) {
        argv.push(os("--ro-bind"));
        argv.push(os("/dev/null"));
        argv.push(file.as_os_str().to_owned());
    }
}

/// The order is the contract (a later bind covers an earlier one): the drivers tmpfs hides sibling
/// runs, and this run's binds go on top.
pub fn bwrap_argv(spec: &SandboxSpec, command: &[OsString]) -> Vec<OsString> {
    bwrap_argv_with(spec, RunDirMode::DriverReadOnly, command)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunDirMode {
    /// The run dir read-only, its lock files masked, the driverctl socket re-bound.
    DriverReadOnly,
    /// One-off runs: the run dir (`report/`) read-write, no lock masks, no driverctl socket; the
    /// egress socket is still re-bound.
    ReportWritable,
}

/// [`bwrap_argv`] with the run-dir profile chosen by `mode`. Every other entry is the
/// same, in the same order.
pub fn bwrap_argv_with(
    spec: &SandboxSpec,
    mode: RunDirMode,
    command: &[OsString],
) -> Vec<OsString> {
    bwrap_argv_masking(spec, mode, &[], command)
}

/// Pure and lexical: keeps only dirs outside `$HOME` and `/tmp`; drops `/`, relative paths,
/// duplicates and ancestors of either (a tmpfs there would hide the sandbox's footing).
pub fn masks_outside(home: &Path, candidates: &[PathBuf]) -> Vec<PathBuf> {
    let mut kept: Vec<PathBuf> = Vec::new();
    for candidate in candidates {
        if placement(candidate, home, &[]) != Placement::Maskable || kept.contains(candidate) {
            continue;
        }
        kept.push(candidate.clone());
    }
    kept
}

/// [`bwrap_argv_with`] plus a tmpfs per mask: app data and config roots outside `$HOME` (relocated
/// `XDG_*`) would stay readable under the read-only root. Masks precede the binds that restore this
/// run's paths.
pub fn bwrap_argv_masking(
    spec: &SandboxSpec,
    mode: RunDirMode,
    masks: &[PathBuf],
    command: &[OsString],
) -> Vec<OsString> {
    let paths = &spec.paths;
    let mut argv: Vec<OsString> = ["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--proc"]
        .iter()
        .map(|s| os(s))
        .collect();
    argv.extend(["/proc", "--tmpfs", "/tmp"].iter().map(|s| os(s)));
    // A bind onto an absent path fails on a read-only root, so `/etc` is a tmpfs with the host
    // entries re-bound, the managed dir as `claude-code`, then remounted read-only.
    argv.push(os("--tmpfs"));
    argv.push(os("/etc"));
    for entry in &spec.etc_entries {
        match entry {
            // `-try`: an entry removed between the listing and the exec must not abort the launch.
            EtcEntry::Bind(path) => {
                argv.push(os("--ro-bind-try"));
                argv.push(path.as_os_str().to_owned());
                argv.push(path.as_os_str().to_owned());
            }
            EtcEntry::Symlink { target, path } => {
                argv.push(os("--symlink"));
                argv.push(target.as_os_str().to_owned());
                argv.push(path.as_os_str().to_owned());
            }
        }
    }
    argv.push(os("--ro-bind"));
    argv.push(paths.config_dir.join("managed").into_os_string());
    argv.push(os("/etc/claude-code"));
    argv.push(os("--remount-ro"));
    argv.push(os("/etc"));
    // `/run` holds root-equivalent sockets (`docker.sock`, the system bus): it is an empty tmpfs,
    // with the runtime dir mounted inside afterwards.
    argv.push(os("--tmpfs"));
    argv.push(os("/run"));
    // Precedes the project, run-dir, config-dir and socket binds, which live under `$HOME`.
    argv.push(os("--size"));
    argv.push(OsString::from(HOME_TMPFS_SIZE.to_string()));
    argv.push(os("--tmpfs"));
    argv.push(spec.home.as_os_str().to_owned());
    // An entry under the project is emitted after the project bind (below), as a later bind covers
    // an earlier one.
    push_home_entries(&mut argv, spec, |path| !path.starts_with(&paths.project));
    // Host roots outside `$HOME` and `/tmp` that hold this app's own state.
    for mask in masks {
        argv.push(os("--tmpfs"));
        argv.push(mask.as_os_str().to_owned());
    }
    let bind = |argv: &mut Vec<OsString>, flag: &str, path: &Path| {
        argv.push(os(flag));
        argv.push(path.as_os_str().to_owned());
        argv.push(path.as_os_str().to_owned());
    };
    bind(&mut argv, "--bind", &paths.project);
    // `$HOME` entries inside the project go on top of its writable bind. Never a launcher binary: a
    // read-only bind of the file `cargo build` replaces fails the build with `EBUSY`.
    push_home_entries(&mut argv, spec, |path| path.starts_with(&paths.project));
    // After the project bind, before the drivers tmpfs; each self-bind precedes its children.
    for guard in &spec.guard_binds {
        match guard {
            GuardBind::SelfBind(path) => bind(&mut argv, "--bind", path),
            GuardBind::Ro(path) => bind(&mut argv, "--ro-bind", path),
        }
    }
    // Hides sibling runs. Must follow the project bind (which would re-mount the drivers dir) and
    // precede the run-dir bind and lock masks. Emitted only when the run dir sits under the drivers
    // dir (`validate_run_dir`).
    let drivers = paths.project.join(DRIVER_RUNS_REL);
    if paths.run_dir.parent() == Some(drivers.as_path()) {
        argv.push(os("--tmpfs"));
        argv.push(drivers.into_os_string());
    }
    match mode {
        RunDirMode::DriverReadOnly => {
            bind(&mut argv, "--ro-bind", &paths.run_dir);
            for lock in ["launcher.lock", "DIRECTION.lock"] {
                argv.push(os("--ro-bind"));
                argv.push(os("/dev/null"));
                argv.push(paths.run_dir.join(lock).into_os_string());
            }
        }
        RunDirMode::ReportWritable => bind(&mut argv, "--bind", &paths.run_dir),
    }
    bind(&mut argv, "--bind", &paths.config_dir);
    // The gate's settings and the shim its hooks call stay unwritable for the driver.
    bind(
        &mut argv,
        "--ro-bind",
        &paths.config_dir.join("settings.json"),
    );
    bind(&mut argv, "--ro-bind", &paths.config_dir.join("bin"));
    // The managed file is also reachable through the writable config dir; the driver must not
    // rewrite it there.
    bind(&mut argv, "--ro-bind", &paths.config_dir.join("managed"));
    if let Some(runtime) = &spec.runtime_dir {
        argv.push(os("--tmpfs"));
        argv.push(runtime.as_os_str().to_owned());
        if mode == RunDirMode::DriverReadOnly && paths.socket.starts_with(runtime) {
            bind(&mut argv, "--bind", &paths.socket);
        }
        if paths.egress_socket.starts_with(runtime) {
            bind(&mut argv, "--bind", &paths.egress_socket);
        }
    }
    // Fresh network (only `lo`), SysV IPC and UTS namespaces; the bridge is the one way out.
    for flag in [
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--unshare-uts",
    ] {
        argv.push(os(flag));
    }
    argv.push(os("--hostname"));
    argv.push(os(SANDBOX_HOSTNAME));
    // A new session drops the controlling terminal, so the model cannot `ioctl(TIOCSTI)` keystrokes
    // into the launching shell.
    argv.push(os("--new-session"));
    argv.push(os("--die-with-parent"));
    argv.push(os("--chdir"));
    argv.push(paths.project.as_os_str().to_owned());
    argv.push(os("--"));
    argv.extend(command.iter().cloned());
    argv
}

/// `<exe> bridge --port <port> --sock <sock> -- <inner...>`; `exe` is readable inside through the
/// read-only root.
pub fn bridged_command(exe: &Path, port: u16, sock: &Path, inner: &[OsString]) -> Vec<OsString> {
    let mut argv = vec![
        exe.as_os_str().to_owned(),
        os("bridge"),
        os("--port"),
        OsString::from(port.to_string()),
        os("--sock"),
        sock.as_os_str().to_owned(),
        os("--"),
    ];
    argv.extend(inner.iter().cloned());
    argv
}

/// Points Claude Code at the bridge (both proxy spellings, loopback exempt), with no gzip bodies
/// (the egress server reads them) and the dummy token. Applied after the scrub.
pub fn egress_env_sets(port: u16) -> Vec<(&'static str, OsString)> {
    let url = OsString::from(format!("http://127.0.0.1:{port}"));
    vec![
        ("ANTHROPIC_BASE_URL", url.clone()),
        ("HTTPS_PROXY", url.clone()),
        ("https_proxy", url.clone()),
        ("HTTP_PROXY", url.clone()),
        ("http_proxy", url),
        ("NO_PROXY", os("127.0.0.1,localhost")),
        ("no_proxy", os("127.0.0.1,localhost")),
        ("CLAUDE_CODE_GZIP_REQUEST_BODIES", os("0")),
        ("CLAUDE_CODE_OAUTH_TOKEN", os(DUMMY_OAUTH_TOKEN)),
    ]
}

/// `--collect` so a failed scope does not stay loaded. The fake shims of the integration tests key
/// on the `--`.
pub fn systemd_run_argv(
    unit: &str,
    runtime_max_sec: Option<u64>,
    inner: &[OsString],
) -> Vec<OsString> {
    let mut argv: Vec<OsString> = ["systemd-run", "--user", "--scope", "--quiet", "--collect"]
        .iter()
        .map(|s| os(s))
        .collect();
    argv.push(OsString::from(format!("--unit={unit}")));
    for property in ["TimeoutStopSec=15", "MemoryMax=6G", "TasksMax=1024"] {
        argv.push(os("-p"));
        argv.push(os(property));
    }
    if let Some(secs) = runtime_max_sec {
        argv.push(os("-p"));
        argv.push(OsString::from(format!("RuntimeMaxSec={secs}")));
    }
    argv.push(os("--"));
    argv.extend(inner.iter().cloned());
    argv
}

/// Linux caps one argv string at 128 KiB (`MAX_ARG_STRLEN`); over it `execve` fails with `E2BIG`
/// after the launch was recorded.
pub const MAX_PROMPT_BYTES: usize = 120 * 1024;

/// The prompt is LAST, after a `--`, so one starting with `-` (a `---` fence) is not read as an
/// option (verified with `claude` 2.1.304).
pub fn claude_argv(prompt: &str, model: &str, max_budget_usd: f64) -> Vec<OsString> {
    let mut driver_argv: Vec<OsString> = vec![os("claude"), os("-p")];
    // Project settings are reloaded mid-session; only the per-run user settings (the gate hooks)
    // may apply.
    driver_argv.extend(["--setting-sources", "user"].iter().map(|s| os(s)));
    driver_argv.extend(["--model", model].iter().map(|s| os(s)));
    driver_argv.extend(
        [
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-mode",
            "bypassPermissions",
            "--max-budget-usd",
        ]
        .iter()
        .map(|s| os(s)),
    );
    driver_argv.push(OsString::from(max_budget_usd.to_string()));
    driver_argv.push(os("--"));
    driver_argv.push(os(prompt));
    driver_argv
}

/// Substitutes `{RUN_DIR}`, `{PROJECT_ROOT}` and `{MODE}`, then appends the `Begin now:` line.
pub fn render_prompt(template: &str, run_dir: &Path, project: &Path, mode: &str) -> String {
    let run_dir = run_dir.display().to_string();
    let mut prompt = template
        .replace("{RUN_DIR}", &run_dir)
        .replace("{PROJECT_ROOT}", &project.display().to_string())
        .replace("{MODE}", mode);
    prompt.push_str(&format!(
        "\n\nBegin now: run Startup, then the Loop, for RUN_DIR={run_dir}."
    ));
    prompt
}

/// `host` minus [`is_stripped_env`], then `GIT_TERMINAL_PROMPT=0` (a push must fail, not wait),
/// then `sets` (later wins). The child gets exactly this map after `env_clear()`.
pub fn child_env(
    host: impl IntoIterator<Item = (OsString, OsString)>,
    sets: &[(&str, OsString)],
) -> BTreeMap<OsString, OsString> {
    let mut env: BTreeMap<OsString, OsString> = host
        .into_iter()
        .filter(|(key, _)| !is_stripped_env(key))
        .collect();
    env.insert(OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0"));
    for (key, value) in sets {
        env.insert(OsString::from(key), value.clone());
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> LaunchPaths {
        LaunchPaths {
            project: PathBuf::from("/work/proj"),
            run_dir: PathBuf::from("/work/proj/.planning/meta-manager/drivers/r1"),
            config_dir: PathBuf::from("/data/driver/ab12cd34/r1/claude-config"),
            socket: PathBuf::from("/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock"),
            egress_socket: PathBuf::from("/run/user/1000/gsdmm-driverctl/egress-ab12cd34.sock"),
        }
    }

    fn spec() -> SandboxSpec {
        SandboxSpec {
            home: PathBuf::from("/home/u"),
            paths: paths(),
            guard_binds: Vec::new(),
            home_binds: vec![
                HomeBind::Ro(PathBuf::from("/home/u/.claude/hooks")),
                HomeBind::Overlay(PathBuf::from("/home/u/.cargo/registry")),
                HomeBind::Tmpfs {
                    path: PathBuf::from("/home/u/.cache"),
                    size: 1_073_741_824,
                },
            ],
            gitconfig: Some(PathBuf::from("/data/driver/ab12cd34/r1/gitconfig")),
            null_masks: vec![PathBuf::from("/home/u/.claude/hooks/token")],
            runtime_dir: Some(PathBuf::from("/run/user/1000")),
            etc_entries: vec![
                EtcEntry::Bind(PathBuf::from("/etc/hosts")),
                EtcEntry::Symlink {
                    target: PathBuf::from("../run/resolv.conf"),
                    path: PathBuf::from("/etc/resolv.conf"),
                },
            ],
        }
    }

    fn strings(argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_report_writable_profile_differs_from_the_driver_profile_in_three_places_only() {
        let spec = spec();
        let command = vec![os("claude"), os("-p")];
        let driver = strings(&bwrap_argv(&spec, &command));
        assert_eq!(
            driver,
            strings(&bwrap_argv_with(
                &spec,
                RunDirMode::DriverReadOnly,
                &command
            ))
        );
        let oneoff = strings(&bwrap_argv_with(
            &spec,
            RunDirMode::ReportWritable,
            &command,
        ));
        let run_dir = spec.paths.run_dir.display().to_string();
        let socket = spec.paths.socket.display().to_string();
        // Rebuild the expected one-off argv from the driver one by applying exactly the
        // three documented differences.
        let mut expected: Vec<String> = Vec::new();
        let mut i = 0;
        while i < driver.len() {
            let triple = &driver[i..(i + 3).min(driver.len())];
            if triple.len() == 3 && triple[0] == "--ro-bind" && triple[1] == run_dir {
                expected.extend(["--bind".to_owned(), run_dir.clone(), run_dir.clone()]);
                i += 3;
            } else if triple.len() == 3
                && ((triple[0] == "--ro-bind"
                    && triple[1] == "/dev/null"
                    && (triple[2].ends_with("launcher.lock")
                        || triple[2].ends_with("DIRECTION.lock")))
                    || (triple[0] == "--bind" && triple[1] == socket))
            {
                i += 3;
            } else {
                expected.push(driver[i].clone());
                i += 1;
            }
        }
        assert_eq!(oneoff, expected);
        assert_eq!(
            driver.len() - oneoff.len(),
            9,
            "two masks and one socket bind"
        );
        let egress = spec.paths.egress_socket.display().to_string();
        assert!(oneoff.contains(&egress), "the egress socket is still bound");
        assert!(!oneoff.iter().any(|a| a.ends_with("launcher.lock")));
    }

    #[test]
    fn the_scope_unit_name_is_prefix_run_hash_and_launch_number() {
        assert_eq!(
            scope_unit_name("r28", "0123abcd", 3),
            "gsdmm-driver-r28-0123abcd-3"
        );
    }

    #[test]
    fn render_prompt_substitutes_the_three_tokens_and_appends_the_begin_line() {
        let out = render_prompt(
            "dir={RUN_DIR} root={PROJECT_ROOT} mode={MODE} again={RUN_DIR}",
            Path::new("/p/.planning/meta-manager/drivers/r1"),
            Path::new("/p"),
            "loop",
        );
        assert_eq!(
            out,
            "dir=/p/.planning/meta-manager/drivers/r1 root=/p mode=loop \
             again=/p/.planning/meta-manager/drivers/r1\n\nBegin now: run Startup, then the \
             Loop, for RUN_DIR=/p/.planning/meta-manager/drivers/r1."
        );
    }

    #[test]
    fn child_env_drops_the_stripped_keys_and_applies_the_sets_last() {
        let host = vec![
            (OsString::from("PATH"), OsString::from("/usr/bin")),
            (OsString::from("SSH_AUTH_SOCK"), OsString::from("/s")),
            (OsString::from("GH_TOKEN"), OsString::from("g")),
            (OsString::from("ANTHROPIC_API_KEY"), OsString::from("a")),
            (OsString::from("CLAUDE_CONFIG_DIR"), OsString::from("/host")),
            (OsString::from("KEEP"), OsString::from("1")),
        ];
        let env = child_env(
            host,
            &[
                ("CLAUDE_CONFIG_DIR", OsString::from("/run-cfg")),
                ("PATH", OsString::from("/cfg/bin:/usr/bin")),
            ],
        );
        let keys: Vec<String> = env
            .keys()
            .map(|k| k.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            keys,
            ["CLAUDE_CONFIG_DIR", "GIT_TERMINAL_PROMPT", "KEEP", "PATH"]
        );
        assert_eq!(env[&OsString::from("CLAUDE_CONFIG_DIR")], "/run-cfg");
        assert_eq!(env[&OsString::from("PATH")], "/cfg/bin:/usr/bin");
    }

    #[test]
    fn child_env_strips_cloud_forge_and_secret_named_variables() {
        let secrets = [
            "AWS_ACCESS_KEY_ID",
            "AWS_SESSION_TOKEN",
            "AZURE_CLIENT_SECRET",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GCP_PROJECT_KEY_ALIAS_TOKEN",
            "GITLAB_TOKEN",
            "GH_ENTERPRISE_TOKEN",
            "GITHUB_PAT",
            "NPM_TOKEN",
            "CARGO_REGISTRY_TOKEN",
            "CARGO_REGISTRIES_X_TOKEN",
            "OPENAI_API_KEY",
            "DB_PASSWORD",
            "my_secret",
            "GIT_ASKPASS",
            "SSH_ASKPASS",
            "GIT_SSH_COMMAND",
            "KUBECONFIG",
        ];
        let mut host: Vec<(OsString, OsString)> = secrets
            .iter()
            .map(|k| (OsString::from(k), OsString::from("v")))
            .collect();
        for keep in ["PATH", "HOME", "TERM", "LANG", "HTTPS_PROXY", "CARGO_HOME"] {
            host.push((OsString::from(keep), OsString::from("v")));
        }
        host.push((
            OsString::from("CLAUDE_CODE_OAUTH_TOKEN"),
            OsString::from("host"),
        ));
        let env = child_env(
            host,
            &[("CLAUDE_CODE_OAUTH_TOKEN", OsString::from("launcher"))],
        );
        for key in secrets {
            assert!(!env.contains_key(&OsString::from(key)), "{key} survived");
        }
        for keep in ["PATH", "HOME", "TERM", "LANG", "HTTPS_PROXY", "CARGO_HOME"] {
            assert!(env.contains_key(&OsString::from(keep)), "{keep} was lost");
        }
        assert_eq!(env[&OsString::from("CLAUDE_CODE_OAUTH_TOKEN")], "launcher");
    }

    #[test]
    fn strip_env_is_the_spike_list() {
        assert_eq!(STRIP_ENV.len(), 14);
        for key in [
            "SSH_AUTH_SOCK",
            "GH_TOKEN",
            "GITHUB_TOKEN",
            "ANTHROPIC_API_KEY",
        ] {
            assert!(STRIP_ENV.contains(&key), "{key}");
        }
    }

    #[test]
    fn bwrap_argv_has_the_fixed_order() {
        let command = vec![OsString::from("claude"), OsString::from("-p")];
        let argv = strings(&bwrap_argv(&spec(), &command));
        let run = "/work/proj/.planning/meta-manager/drivers/r1";
        let expected: Vec<String> = [
            "bwrap",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/etc",
            "--ro-bind-try",
            "/etc/hosts",
            "/etc/hosts",
            "--symlink",
            "../run/resolv.conf",
            "/etc/resolv.conf",
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/managed",
            "/etc/claude-code",
            "--remount-ro",
            "/etc",
            "--tmpfs",
            "/run",
            "--size",
            "268435456",
            "--tmpfs",
            "/home/u",
            "--ro-bind",
            "/home/u/.claude/hooks",
            "/home/u/.claude/hooks",
            "--overlay-src",
            "/home/u/.cargo/registry",
            "--tmp-overlay",
            "/home/u/.cargo/registry",
            "--size",
            "1073741824",
            "--tmpfs",
            "/home/u/.cache",
            "--ro-bind",
            "/data/driver/ab12cd34/r1/gitconfig",
            "/home/u/.gitconfig",
            "--ro-bind",
            "/dev/null",
            "/home/u/.claude/hooks/token",
            "--bind",
            "/work/proj",
            "/work/proj",
            "--tmpfs",
            "/work/proj/.planning/meta-manager/drivers",
            "--ro-bind",
            run,
            run,
            "--ro-bind",
            "/dev/null",
            &format!("{run}/launcher.lock"),
            "--ro-bind",
            "/dev/null",
            &format!("{run}/DIRECTION.lock"),
            "--bind",
            "/data/driver/ab12cd34/r1/claude-config",
            "/data/driver/ab12cd34/r1/claude-config",
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/settings.json",
            "/data/driver/ab12cd34/r1/claude-config/settings.json",
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/bin",
            "/data/driver/ab12cd34/r1/claude-config/bin",
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/managed",
            "/data/driver/ab12cd34/r1/claude-config/managed",
            "--tmpfs",
            "/run/user/1000",
            "--bind",
            "/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock",
            "/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock",
            "--bind",
            "/run/user/1000/gsdmm-driverctl/egress-ab12cd34.sock",
            "/run/user/1000/gsdmm-driverctl/egress-ab12cd34.sock",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let tail = "--unshare-pid --unshare-net --unshare-ipc --unshare-uts --hostname \
                    gsdmm-sandbox --new-session --die-with-parent --chdir /work/proj -- \
                    claude -p";
        let (head, rest) = argv.split_at(expected.len());
        assert_eq!(head, expected);
        assert_eq!(rest.join(" "), tail);
    }

    /// The index of the adjacent `flag, path` pair (or `flag, path, path` bind).
    fn pos(argv: &[String], flag: &str, path: &str) -> usize {
        let hits: Vec<usize> = (0..argv.len().saturating_sub(1))
            .filter(|&i| argv[i] == flag && argv[i + 1] == path)
            .collect();
        assert_eq!(hits.len(), 1, "{flag} {path} must appear exactly once");
        hits[0]
    }

    const DRIVERS: &str = "/work/proj/.planning/meta-manager/drivers";

    #[test]
    fn sibling_runs_are_hidden_by_a_tmpfs_before_the_run_dir_is_re_bound() {
        let argv = strings(&bwrap_argv(&spec(), &[OsString::from("claude")]));
        let run = format!("{DRIVERS}/r1");
        let project = pos(&argv, "--bind", "/work/proj");
        let tmpfs = pos(&argv, "--tmpfs", DRIVERS);
        let run_bind = pos(&argv, "--ro-bind", &run);
        let lock = argv
            .iter()
            .position(|a| a == &format!("{run}/launcher.lock"))
            .unwrap();
        let direction = argv
            .iter()
            .position(|a| a == &format!("{run}/DIRECTION.lock"))
            .unwrap();
        let cfg = pos(&argv, "--bind", "/data/driver/ab12cd34/r1/claude-config");
        let settings = pos(
            &argv,
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/settings.json",
        );
        let bin = pos(
            &argv,
            "--ro-bind",
            "/data/driver/ab12cd34/r1/claude-config/bin",
        );
        let runtime = pos(&argv, "--tmpfs", "/run/user/1000");
        let sock = pos(
            &argv,
            "--bind",
            "/run/user/1000/gsdmm-driverctl/r1-ab12cd34.sock",
        );
        assert_eq!(
            tmpfs,
            project + 3,
            "the tmpfs follows the project bind triple"
        );
        assert_eq!(run_bind, tmpfs + 2, "the run-dir ro-bind follows the tmpfs");
        assert!(run_bind < lock && lock < direction && direction < cfg);
        assert!(cfg < settings && settings < bin && bin < runtime && runtime < sock);
    }

    #[test]
    fn home_entries_under_the_project_follow_the_project_bind() {
        // A later bind covers an earlier one, so entries, gitconfig and masks under the project
        // must follow its bind.
        let mut s = spec();
        s.home = PathBuf::from("/work");
        s.home_binds = vec![
            HomeBind::Ro(PathBuf::from("/work/tools")),
            HomeBind::Ro(PathBuf::from("/work/proj/tools/bin")),
            HomeBind::Overlay(PathBuf::from("/work/proj/vendor/cache")),
            HomeBind::Tmpfs {
                path: PathBuf::from("/work/proj/scratch"),
                size: 4096,
            },
        ];
        s.gitconfig = Some(PathBuf::from("/data/gitconfig"));
        s.null_masks = vec![
            PathBuf::from("/work/.npmrc"),
            PathBuf::from("/work/proj/.npmrc"),
        ];
        let argv = strings(&bwrap_argv(&s, &[OsString::from("claude")]));
        let project = pos(&argv, "--bind", "/work/proj");
        let before = |i: usize| i < project;
        // Outside the project: before the project bind.
        assert!(before(pos(&argv, "--ro-bind", "/work/tools")));
        assert!(before(pos(&argv, "--ro-bind", "/data/gitconfig")));
        let masks: Vec<usize> = (0..argv.len())
            .filter(|&i| argv[i] == "/dev/null" && argv[i - 1] == "--ro-bind")
            .filter(|&i| argv[i + 1].ends_with(".npmrc"))
            .collect();
        assert_eq!(masks.len(), 2);
        assert!(before(masks[0]) && argv[masks[0] + 1] == "/work/.npmrc");
        // Under the project: after it.
        assert!(pos(&argv, "--ro-bind", "/work/proj/tools/bin") > project);
        assert!(pos(&argv, "--overlay-src", "/work/proj/vendor/cache") > project);
        assert!(pos(&argv, "--tmpfs", "/work/proj/scratch") > project);
        assert!(masks[1] > project && argv[masks[1] + 1] == "/work/proj/.npmrc");
        // Every entry appears once, none is dropped.
        assert_eq!(
            argv.iter().filter(|a| *a == "/work/proj/tools/bin").count(),
            2
        );
    }

    #[test]
    fn a_symlink_entry_inside_the_project_is_left_to_the_project_bind() {
        let mut s = spec();
        s.home = PathBuf::from("/work");
        let link = |path: &str| HomeBind::Symlink {
            target: PathBuf::from("/usr/lib/npm/bin/npm-cli.js"),
            path: PathBuf::from(path),
        };
        s.home_binds = vec![link("/work/bin/npm"), link("/work/proj/tools/npm")];
        s.etc_entries.clear();
        let argv = strings(&bwrap_argv(&s, &[OsString::from("claude")]));
        let at = pos(&argv, "--symlink", "/usr/lib/npm/bin/npm-cli.js");
        assert_eq!(argv[at + 2], "/work/bin/npm");
        assert!(at < pos(&argv, "--bind", "/work/proj"));
        assert!(
            !argv.iter().any(|a| a == "/work/proj/tools/npm"),
            "{argv:?}"
        );
    }

    #[test]
    fn a_config_dir_under_the_drivers_dir_is_bound_after_the_hiding_tmpfs() {
        let mut s = spec();
        let cfg = format!("{DRIVERS}/cfg");
        s.paths.config_dir = PathBuf::from(&cfg);
        let argv = strings(&bwrap_argv(&s, &[OsString::from("claude")]));
        let tmpfs = pos(&argv, "--tmpfs", DRIVERS);
        assert!(pos(&argv, "--bind", &cfg) > tmpfs);
        assert!(pos(&argv, "--ro-bind", &format!("{cfg}/settings.json")) > tmpfs);
        assert!(pos(&argv, "--ro-bind", &format!("{cfg}/bin")) > tmpfs);
    }

    #[test]
    fn no_drivers_tmpfs_unless_the_run_dir_sits_directly_under_the_projects_drivers_dir() {
        for run in [
            "/work/proj/r1",
            "/other/.planning/meta-manager/drivers/r1",
            "/work/proj/.planning/meta-manager/drivers/a/r1",
        ] {
            let mut s = spec();
            s.paths.run_dir = PathBuf::from(run);
            let argv = strings(&bwrap_argv(&s, &[OsString::from("claude")]));
            for i in 0..argv.len() - 1 {
                if argv[i] == "--tmpfs" {
                    assert!(
                        !argv[i + 1].ends_with(".planning/meta-manager/drivers")
                            && argv[i + 1] != "/work/proj",
                        "{run}: unexpected tmpfs {}",
                        argv[i + 1]
                    );
                }
            }
            // The golden minus the pair.
            let base = strings(&bwrap_argv(&spec(), &[OsString::from("claude")]));
            let mut want: Vec<String> = base.clone();
            let t = pos(&base, "--tmpfs", DRIVERS);
            want.drain(t..t + 2);
            for e in &mut want {
                if e.starts_with("/work/proj/.planning/meta-manager/drivers/r1") {
                    *e = e.replacen("/work/proj/.planning/meta-manager/drivers/r1", run, 1);
                }
            }
            assert_eq!(argv, want, "{run}");
        }
    }

    #[test]
    fn systemd_run_argv_wraps_the_inner_command_after_a_double_dash() {
        let inner = vec![OsString::from("bwrap"), OsString::from("--x")];
        let argv = strings(&systemd_run_argv(
            "gsdmm-driver-r1-ab12cd34-2",
            None,
            &inner,
        ));
        assert_eq!(
            argv[..6],
            [
                "systemd-run",
                "--user",
                "--scope",
                "--quiet",
                "--collect",
                "--unit=gsdmm-driver-r1-ab12cd34-2"
            ]
        );
        assert_eq!(argv[argv.len() - 3..], ["--", "bwrap", "--x"]);
        assert!(argv.iter().any(|a| a == "TimeoutStopSec=15"));
        assert!(!argv.iter().any(|a| a.starts_with("RuntimeMaxSec")));

        let timed = strings(&systemd_run_argv("u", Some(3900), &inner));
        assert!(timed.iter().any(|a| a == "RuntimeMaxSec=3900"));
    }

    #[test]
    fn claude_argv_is_the_headless_spike_command() {
        let argv = strings(&claude_argv("do it", "opus", 10.0));
        assert_eq!(
            argv,
            [
                "claude",
                "-p",
                "--setting-sources",
                "user",
                "--model",
                "opus",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "bypassPermissions",
                "--max-budget-usd",
                "10",
                "--",
                "do it"
            ]
        );
    }

    #[test]
    fn claude_argv_keeps_a_dash_leading_prompt_after_the_double_dash() {
        let argv = strings(&claude_argv("---\ntitle: x\n---", "opus", 10.0));
        let n = argv.len();
        assert_eq!(argv[n - 2], "--");
        assert_eq!(argv[n - 1], "---\ntitle: x\n---");
        assert_eq!(argv.iter().filter(|a| *a == "--").count(), 1);
    }

    #[test]
    fn from_host_keeps_only_null_masks_that_exist_inside_a_read_only_bind() {
        let home = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(home.path().join(".ssh")).unwrap();
        std::fs::write(home.path().join(".claude.json"), "{}").unwrap();
        std::fs::create_dir_all(home.path().join(".cargo/bin")).unwrap();
        std::fs::write(home.path().join(".cargo/bin/credentials"), "x").unwrap();
        let setup = HomeSetup {
            binds: vec![HomeBind::Ro(home.path().join(".cargo"))],
            gitconfig: Some(PathBuf::from("/state/gitconfig")),
            ..HomeSetup::default()
        };
        std::fs::write(home.path().join(".cargo/credentials.toml"), "x").unwrap();
        let dirs = HostDirs::resolve(home.path(), |_| None);
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &setup);
        // `.claude.json` exists but is in no bind (the tmpfs hides it); the cargo
        // credentials file is inside the read-only `.cargo` entry.
        assert_eq!(
            spec.null_masks,
            [home.path().join(".cargo/credentials.toml")]
        );
        assert_eq!(spec.home_binds, setup.binds);
        assert_eq!(spec.gitconfig, setup.gitconfig);
    }

    /// A scratch directory that is neither under `/tmp` nor under the fake home, or
    /// `None` (the test then has nothing to prove) when the build tree is under `/tmp`.
    fn outside_tmp_dir() -> Option<tempfile::TempDir> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&base).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("dck-profile-")
            .tempdir_in(base)
            .unwrap();
        if dir.path().starts_with("/tmp") {
            eprintln!("skipped: the build tree is under /tmp");
            return None;
        }
        Some(dir)
    }

    #[test]
    fn from_host_with_masks_the_relocated_claude_credentials_outside_home() {
        let home = tempfile::TempDir::new().unwrap();
        let Some(outside) = outside_tmp_dir() else {
            return;
        };
        let profile = outside.path().join("work");
        std::fs::create_dir_all(profile.join("agents")).unwrap();
        std::fs::write(profile.join(".credentials.json"), "{}").unwrap();
        std::fs::write(profile.join(".claude.json"), "{}").unwrap();
        let setup = HomeSetup::default();
        let env = |name: &str| (name == "CLAUDE_CONFIG_DIR").then(|| profile.clone().into());
        let dirs = HostDirs::resolve(home.path(), env);
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &setup);
        assert_eq!(
            spec.null_masks,
            [
                profile.join(".credentials.json"),
                profile.join(".claude.json")
            ],
            "no bind covers them, the read-only root would show them"
        );

        // Under `/tmp` the sandbox's own empty tmpfs already hides them.
        let tmp_profile = home.path().join("p");
        std::fs::create_dir_all(&tmp_profile).unwrap();
        std::fs::write(tmp_profile.join(".credentials.json"), "{}").unwrap();
        let env = |name: &str| (name == "CLAUDE_CONFIG_DIR").then(|| tmp_profile.clone().into());
        let dirs = HostDirs::resolve(Path::new("/nonexistent/home"), env);
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &setup);
        assert!(spec.null_masks.is_empty(), "{:?}", spec.null_masks);
    }

    #[test]
    fn from_host_with_masks_the_run_token_where_token_path_puts_it() {
        let home = tempfile::TempDir::new().unwrap();
        let token = home.path().join("cfg/gsd-meta-manager/driver-oauth-token");
        std::fs::create_dir_all(token.parent().unwrap()).unwrap();
        std::fs::write(&token, "t").unwrap();
        let mut dirs = HostDirs::resolve(home.path(), |_| None);
        dirs.run_token = Some(token.clone());

        // Inside a read-only bind: masked with /dev/null (WR-02).
        let bound = HomeSetup {
            binds: vec![HomeBind::Ro(home.path().join("cfg"))],
            ..HomeSetup::default()
        };
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &bound);
        assert_eq!(spec.null_masks, std::slice::from_ref(&token));

        // In no bind: the tmpfs `$HOME` hides it, so the argv gains nothing.
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &HomeSetup::default());
        assert!(spec.null_masks.is_empty());
    }

    #[test]
    fn from_host_with_takes_the_runtime_dir_from_the_resolved_dirs() {
        let home = Path::new("/home/u");
        let env = |name: &str| (name == "XDG_RUNTIME_DIR").then(|| "/run/user/9".into());
        let dirs = HostDirs::resolve(home, env);
        let spec = SandboxSpec::from_host_with(paths(), &dirs, &HomeSetup::default());
        assert_eq!(spec.runtime_dir, Some(PathBuf::from("/run/user/9")));
        let none = SandboxSpec::from_host_with(
            paths(),
            &HostDirs::resolve(home, |_| None),
            &HomeSetup::default(),
        );
        assert_eq!(none.runtime_dir, None);
    }
}
