//! The launch loop: host-side owner of one run while the driver lives.
//! Order: validate, take the run lock before any write, open store and socket, launch until the run
//! ends (relaunching under the same lock), compare and push only once the scopes are proved gone,
//! drop the store last so the lock outlives the terminal status.
//! Hard caps are enforced here, outside the sandbox.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::Utc;
use rustix::process::Signal;
use serde_json::Value;

use super::auth::{host_access_token, resolve_launch_token, AuthError, TokenSource};
use super::config_dir::{
    driver_root, resolve_current_exe, run_state_dir_in, sandbox_dir_masks, seed, snapshot_exe,
    SeedSpec, HOST_MANAGED_DIR,
};
use super::egress::upstream::Upstream;
use super::egress::{
    self, EgressHandle, EgressServer, EgressSpec, EgressStats, TokenProvider, INFERENCE_HOST,
};
use super::gate::{new_tripped, trip, tripped_cap, CapGate, Tripped};
use super::home::HomeSetup;
use super::host::{decide, detect, protections_absent, Posture, DETECT_BUDGET};
use super::host_dirs::HostDirs;
use super::outcome::{self, LaunchEnd, StreamAccumulator, StreamSummary, Verdict};
use super::process::{
    respawn_detached, run_bounded, spawn_launch_child, CAPTURE_FINISH_BUDGET, MAX_STREAM_LINE,
};
use super::prompt::{self, ResolvedPrompt};
use super::push;
use super::push::own_git::own_project_data;
use super::push::planted::{
    self,
    across_runs::{self, Begun},
};
use super::sandbox::{
    bridged_command, bwrap_argv_masking, child_env, claude_argv, common_env_sets, egress_env_sets,
    render_prompt, scope_unit_name, systemd_run_argv, LaunchPaths, RunDirMode, SandboxSpec,
    BRIDGE_PORT, MAX_PROMPT_BYTES,
};
use super::{scope, LauncherError, SpentCap};
use crate::driver::direction::{direction_lock_path, sweep_stale_temps};
use crate::driver::kill::{signal_group, DRIVER_TEARDOWN_GRACE};
use crate::driver::lock::{
    acquire_at_with_retry, ensure_lock_file, probe_at, read_holder_at, run_lock_path, LockProbe,
    ACQUIRE_RETRY_BUDGET,
};
use crate::driver::steer::read_items;
use crate::driver_templates::lint::{control_line, lint_direction, Finding};
use crate::driverctl::counters::outstanding_dispatch;
use crate::driverctl::log::parse_log;
use crate::driverctl::serve::{
    bind_run_socket, hash8, install_signal_handlers, lock_store, socket_path, spawn_accept_loop,
    stop_escalated, tick_once, valid_run_id, validate_run_dir, EmbeddedServer, DRIVERS_REL,
    STALE_TEMP_AGE, TICK,
};
use crate::driverctl::store::{
    CapLimits, DriverSpec, LaunchPosture, LaunchSpec, RunState, RunStore, TerminalOutcome,
    TerminalStatus, EXTRA_ACTIVE_SECONDS, EXTRA_INFERENCE_REQUESTS, EXTRA_PLANTED, LOG_FILE,
    STATE_FILE,
};
use crate::envelope::policy::EnvelopePolicy;
use crate::error::LockError;
use crate::state_reader::driver_frontmatter::{read_run_file_capped, ItemState, RunStatus};

const SCOPE_STOP_BUDGET: Duration = Duration::from_secs(30);

/// The scope's `TimeoutStopSec=15` makes systemd `SIGKILL` within this.
const USER_STOP_BUDGET: Duration = Duration::from_secs(60);

/// Counted after the scope is stopped; then the child itself is killed.
const CHILD_EXIT_WAIT: Duration = Duration::from_secs(5);

const CHILD_POLL: Duration = Duration::from_millis(100);

/// The daemon probes the host and retries the lock first, so this covers both; a daemon that exits
/// is reported at once.
pub(crate) const DETACH_BUDGET: Duration = Duration::from_secs(60);
const _: () = assert!(
    DETACH_BUDGET.as_millis() > DETECT_BUDGET.as_millis() + ACQUIRE_RETRY_BUDGET.as_millis()
);

pub(crate) const DETACH_POLL: Duration = Duration::from_millis(100);

const DETACH_LOG_LINES: usize = 20;

/// Added to the remaining wall clock, so the monitor trips first and systemd only backstops a dead
/// one.
const RUNTIME_MAX_GRACE_S: u64 = 300;

const ACTIVE_PERSIST_EVERY: Duration = Duration::from_secs(15);

/// Header-free, under the run's launcher state directory.
const EGRESS_LOG: &str = "egress.log";

const HOST_PROXY_WARNING: &str = "driver launch: this host routes HTTPS through a proxy (HTTPS_PROXY); the sandbox's egress proxy connects directly and does not chain through it, see docs/DRIVER-SANDBOX.md";

/// Provider routing variables the driver never gets (`sandbox::ROUTING_STRIP_ENV`); the `bool`
/// marks switches where `0` and `false` mean off.
const GATEWAY_ENV: &[(&str, bool)] = &[
    ("ANTHROPIC_BASE_URL", false),
    ("ANTHROPIC_CUSTOM_HEADERS", false),
    ("ALL_PROXY", false),
    ("all_proxy", false),
    ("CLAUDE_CODE_USE_BEDROCK", true),
    ("CLAUDE_CODE_USE_VERTEX", true),
    ("CLAUDE_CODE_USE_FOUNDRY", true),
];

fn gateway_vars_set(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<&'static str> {
    GATEWAY_ENV
        .iter()
        .filter(|(name, switch)| {
            get(name).is_some_and(|value| {
                let value = value.to_string_lossy();
                let value = value.trim();
                !value.is_empty()
                    && !(*switch && matches!(value.to_ascii_lowercase().as_str(), "0" | "false"))
            })
        })
        .map(|(name, _)| *name)
        .collect()
}

/// Sandbox inference goes to the public Anthropic API only.
fn gateway_warning(names: &[&str]) -> String {
    format!(
        "driver launch: {} set in this environment; the driver does not get it, and its inference goes to api.anthropic.com only (a gateway, Bedrock, Vertex or Foundry setup is unsupported), see docs/DRIVER-SANDBOX.md",
        names.join(", ")
    )
}

const EXTRA_AUTH_RELAUNCHES: &str = "auth_relaunches";

/// The master prompt's `{MODE}` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopMode {
    /// One driver context for the whole run.
    Loop,
    FreshPerItem,
}

impl LoopMode {
    pub fn as_str(self) -> &'static str {
        match self {
            LoopMode::Loop => "loop",
            LoopMode::FreshPerItem => "fresh-per-item",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaunchOptions {
    /// The project root (the registry path of the resolved alias).
    pub project: PathBuf,
    pub alias: String,
    pub run_id: String,
    /// `None` runs the embedded `driver-prompt/X.Y.Z`; a file is recorded as `custom:<sha8>`.
    pub prompt_file: Option<PathBuf>,
    pub model: String,
    pub loop_mode: LoopMode,
    pub max_budget_usd: f64,
    /// Enforced by [`CapGate`] and [`CapMonitor`].
    pub limits: CapLimits,
    /// `--unsandboxed`: a process group without `bwrap` or scope. Per launch; there is no config
    /// default.
    pub unsandboxed: bool,
    /// `preferences.driver.open_pr`: the end-of-run push may open a pull request; off unless the
    /// user turned it on.
    pub open_pr: bool,
    /// What the end-of-run push checks a pull request against.
    pub pr_policy: EnvelopePolicy,
    /// CONNECT allowlist; empty means no CONNECT egress. Unused without a proxy.
    pub egress_allow: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchSummary {
    /// `stopped`, `done`, `crashed`, ...
    pub status: String,
    pub reason: Option<String>,
    pub launches: u32,
}

fn io_error(context: &str, err: impl std::fmt::Display) -> LauncherError {
    LauncherError::Io {
        detail: format!("{context}: {err}"),
    }
}

/// A library caller bypasses the clap parsers and can pass NaN, infinite or non-positive caps.
fn check_limits(opts: &LaunchOptions) -> Result<(), LauncherError> {
    let ok = |v: f64, max: f64| v.is_finite() && v > 0.0 && v <= max;
    if !ok(opts.max_budget_usd, crate::cli::MAX_BUDGET_USD) {
        return Err(io_error(
            "--max-budget-usd",
            format!("{} is not a finite positive amount", opts.max_budget_usd),
        ));
    }
    if let Some(minutes) = opts.limits.wall_clock_min {
        if !ok(minutes, crate::cli::MAX_CAP_MINUTES) {
            return Err(io_error(
                "--cap-minutes",
                format!("{minutes} is not a finite positive number of minutes"),
            ));
        }
    }
    Ok(())
}

/// Strict lint plus `control: run`, before anything is written or spent (a paused launch would pay
/// startup only to stop). Warnings never refuse.
fn preflight_direction(run_dir: &Path) -> Result<(), LauncherError> {
    let path = run_dir.join("DIRECTION.md");
    // Capped read, so a planted FIFO or oversized file is refused, not hung on.
    let bytes = read_run_file_capped(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            LauncherError::DirectionInvalid {
                problems: vec!["DIRECTION.md not found; create the run with driver new".to_owned()],
            }
        } else {
            io_error(&format!("read {}", path.display()), e)
        }
    })?;
    let text = String::from_utf8(bytes).map_err(|e| {
        io_error(
            &format!("read {}", path.display()),
            std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        )
    })?;
    let report = lint_direction(&text);
    if !report.is_clean() {
        return Err(LauncherError::DirectionInvalid {
            problems: report.problems.iter().map(ToString::to_string).collect(),
        });
    }
    if let Some((line, word)) = control_line(&text).filter(|(_, word)| word != "run") {
        let finding = Finding {
            line,
            message: format!("control is {word}; set - control: run to launch"),
        };
        return Err(LauncherError::DirectionInvalid {
            problems: vec![finding.to_string()],
        });
    }
    Ok(())
}

/// The sandbox writes only the project, so with a git directory outside it (a submodule) a paid run
/// could commit nothing. `project` must be canonical.
fn check_git_dir(project: &Path) -> Result<(), LauncherError> {
    let refuse = |reason: &str| {
        Err(LauncherError::InvalidRun {
            detail: format!(
                "{reason}; the sandbox shows the driver only the project, so it could not \
                 commit. Launch from a normal clone"
            ),
        })
    };
    let dot_git = project.join(".git");
    let git_dir = match fs::symlink_metadata(&dot_git) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io_error("look at the project's .git", e)),
        Ok(meta) if meta.is_file() => planted::gitfile_target(&dot_git),
        Ok(_) => Some(dot_git),
    };
    match git_dir.and_then(|dir| fs::canonicalize(dir).ok()) {
        Some(dir) if !dir.is_dir() => refuse("the .git of this project names no git directory"),
        Some(dir) if dir.starts_with(project) => Ok(()),
        Some(_) => {
            refuse("the git directory of this project lies outside it (as in a submodule checkout)")
        }
        None => refuse("the git directory that the .git of this project names cannot be found"),
    }
}

/// The source, not the content, decides the version: a file equal to the embedded prompt is still
/// `custom:`. Read in the launching process.
fn resolve_prompt(opts: &LaunchOptions) -> Result<(ResolvedPrompt, String), LauncherError> {
    match &opts.prompt_file {
        None => {
            let resolved = prompt::embedded();
            let label = format!("embedded prompt {}", resolved.version);
            Ok((resolved, label))
        }
        Some(path) => {
            let label = format!("prompt file {}", path.display());
            let text = fs::read_to_string(path).map_err(|e| io_error(&label, e))?;
            Ok((prompt::custom(text), label))
        }
    }
}

/// Before any write: an empty one makes `claude -p` wait on `/dev/null` stdin, over
/// [`MAX_PROMPT_BYTES`] `execve` fails with `E2BIG`.
fn check_prompt(
    template: &str,
    source: &str,
    run_dir: &Path,
    project: &Path,
    mode: &str,
) -> Result<(), LauncherError> {
    if template.trim().is_empty() {
        return Err(io_error(source, "the template is empty"));
    }
    let rendered = render_prompt(template, run_dir, project, mode).len();
    if rendered > MAX_PROMPT_BYTES {
        return Err(io_error(
            source,
            format!(
                "the rendered prompt is {rendered} bytes, over the {MAX_PROMPT_BYTES}-byte \
                 limit of one command-line argument"
            ),
        ));
    }
    Ok(())
}

struct Session {
    store: Arc<Mutex<RunStore>>,
    stop: Arc<AtomicBool>,
    server: Option<EmbeddedServer>,
    sock: PathBuf,
}

impl Session {
    /// The store takes the run lock; a refusal here records no launch.
    fn start(
        run_dir: &Path,
        project: &Path,
        lock: crate::driver::lock::RunLock,
        sock: &Path,
    ) -> Result<Session, LauncherError> {
        let store = RunStore::open(run_dir, project, lock)?;
        let listener = bind_run_socket(sock)?;
        let store = Arc::new(Mutex::new(store));
        let stop = Arc::new(AtomicBool::new(false));
        let server = match spawn_accept_loop(listener, Arc::clone(&store), Arc::clone(&stop)) {
            Ok(server) => server,
            Err(e) => {
                let _ = fs::remove_file(sock);
                return Err(io_error("spawn the accept thread", e));
            }
        };
        Ok(Session {
            store,
            stop,
            server: Some(server),
            sock: sock.to_owned(),
        })
    }

    /// After this no request writes to the store.
    fn stop_serving(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(server) = self.server.take() {
            server.shutdown();
        }
    }

    /// Drops the store LAST, so the run lock is released after everything is on disk.
    fn close(mut self) -> LaunchSummary {
        self.stop_serving();
        let _ = fs::remove_file(&self.sock);
        let summary = {
            let guard = lock_store(&self.store);
            let state = guard.state();
            LaunchSummary {
                status: state.status.as_str().to_owned(),
                reason: state.status_reason.clone(),
                launches: state.launches,
            }
        };
        match Arc::try_unwrap(self.store) {
            Ok(mutex) => drop(mutex.into_inner().unwrap_or_else(PoisonError::into_inner)),
            // A handler is still running past its timeouts: the process exits
            // right after this returns, and the kernel releases the lock then.
            Err(_still_shared) => {}
        }
        summary
    }
}

struct LaunchContext {
    opts: LaunchOptions,
    template: String,
    /// `driver-prompt/X.Y.Z` or `custom:<sha8>`.
    prompt_version: String,
    token: super::auth::LaunchToken,
    project: PathBuf,
    run_dir: PathBuf,
    run_id: String,
    state_dir: PathBuf,
    config_dir: PathBuf,
    sock: PathBuf,
    /// Beside the driverctl socket; only a bwrap-scope launch binds it.
    egress_sock: PathBuf,
    /// The sandbox runs it as `bridge`.
    binary: PathBuf,
    /// `CLAUDE_CONFIG_DIR`, `XDG_*`; `host_dirs.home` is the host `$HOME`.
    host_dirs: HostDirs,
    /// The sandbox's `$HOME` allowlist and per-run gitconfig.
    home_setup: HomeSetup,
    /// The launcher's per-user data root (the push mirror lives under it).
    driver_root: PathBuf,
    /// Set by `SIGTERM`/`SIGINT` (`driver stop`).
    user_stop: Arc<AtomicBool>,
    posture: Posture,
    /// Whether `bwrap` supports the registry overlay (`protections_absent`).
    overlay: bool,
    /// Shared with the store's gate.
    tripped: Tripped,
}

/// The systemd scope when sandboxed, the process group with `--unsandboxed`.
pub(crate) enum Containment {
    Scope {
        /// Includes the `.scope` suffix.
        unit: String,
    },
    /// Equals the driver's pid. A process that `setsid`s escapes, which is why the mode is opt-in.
    Group { pgid: u32 },
}

impl Containment {
    /// `systemctl stop` signals the whole cgroup (`setsid` grandchildren too) on a helper thread
    /// while `child` is reaped here, since its zombie would keep the cgroup non-empty. A child
    /// still alive after a grace period is killed directly.
    pub(crate) fn stop(&self, child: &mut Child) {
        let stopper = match self {
            Containment::Group { pgid } => {
                stop_group(*pgid, child);
                return;
            }
            Containment::Scope { unit } => {
                let unit = unit.clone();
                std::thread::Builder::new()
                    .name("scope-stop".to_owned())
                    .spawn(move || {
                        run_bounded(
                            "systemctl",
                            &["--user".into(), "stop".into(), unit.into()],
                            None,
                            &[],
                            USER_STOP_BUDGET,
                        )
                    })
                    .ok()
            }
        };
        let mut stopper_done_at: Option<Instant> = None;
        loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            if stopper_done_at.is_none() && stopper.as_ref().is_none_or(|h| h.is_finished()) {
                stopper_done_at = Some(Instant::now());
            }
            if stopper_done_at.is_some_and(|at| at.elapsed() >= CHILD_EXIT_WAIT) {
                let _ = child.kill();
                break;
            }
            // A second Ctrl-C / SIGTERM cuts the grace short; `bwrap` is the namespace init, so
            // killing it takes the sandbox.
            if stop_escalated() {
                let _ = child.kill();
                // The `systemctl stop` helper finishes on its own; do not wait for it.
                return;
            }
            std::thread::sleep(CHILD_POLL);
        }
        if let Some(handle) = stopper {
            let _ = handle.join();
        }
    }
}

impl Containment {
    /// Beyond `--die-with-parent`, after the driver exited by itself. Best effort.
    pub(crate) fn stop_leftovers(&self) {
        match self {
            // The leader is already reaped; this is best effort for the rest of
            // the group (a background job the driver left behind).
            Containment::Group { pgid } => {
                let _ = signal_group(*pgid, Signal::KILL);
            }
            Containment::Scope { unit } => {
                let _ = run_bounded(
                    "systemctl",
                    &["--user".into(), "stop".into(), unit.into()],
                    None,
                    &[],
                    SCOPE_STOP_BUDGET,
                );
            }
        }
    }
}

/// `SIGTERM`, up to [`DRIVER_TEARDOWN_GRACE`], then `SIGKILL` to the group even if the leader
/// exited, so a descendant ignoring `SIGTERM` does not survive. The caller reaps `child`.
fn stop_group(pgid: u32, child: &mut Child) {
    let _ = signal_group(pgid, Signal::TERM);
    let deadline = Instant::now() + DRIVER_TEARDOWN_GRACE;
    while Instant::now() < deadline && !stop_escalated() {
        if !matches!(child.try_wait(), Ok(None)) {
            break;
        }
        std::thread::sleep(CHILD_POLL);
    }
    let _ = signal_group(pgid, Signal::KILL);
}

struct Exited {
    rc: i32,
    stream: StreamSummary,
    /// The launcher stopped it because the user asked (`driver stop`).
    user_stopped: bool,
    tripped: Option<String>,
    /// All zero without an egress server.
    egress: EgressStats,
}

struct Waited {
    status: std::process::ExitStatus,
    user_stopped: bool,
    tripped: Option<String>,
}

/// Blocks until the run ends. The driver's stdin is `/dev/null`; no terminal or `tmux` is involved.
pub fn launch(opts: LaunchOptions) -> Result<LaunchSummary, LauncherError> {
    if !valid_run_id(&opts.run_id) {
        return Err(LauncherError::InvalidRun {
            detail: format!("run id {:?} is not a plain run id", opts.run_id),
        });
    }
    let requested_run_dir = opts.project.join(DRIVERS_REL).join(&opts.run_id);
    let (run_dir, run_id) = validate_run_dir(&opts.project, &requested_run_dir)?;
    // Before the lock, any write, the token and the prompt.
    preflight_direction(&run_dir)?;
    let project = fs::canonicalize(&opts.project)
        .map_err(|e| io_error(&format!("project {}", opts.project.display()), e))?;
    if !opts.unsandboxed {
        check_git_dir(&project)?;
    }
    check_limits(&opts)?;

    // Before the lock, so a refusal writes nothing.
    let token = resolve_launch_token(Utc::now()).map_err(|e| LauncherError::Auth {
        detail: e.to_string(),
    })?;
    let (resolved, source) = resolve_prompt(&opts)?;
    check_prompt(
        &resolved.template,
        &source,
        &run_dir,
        &project,
        opts.loop_mode.as_str(),
    )?;
    let root = driver_root().ok_or_else(|| LauncherError::Io {
        detail: "no per-user data directory is available for the launcher state".to_owned(),
    })?;
    let home = dirs::home_dir().ok_or_else(|| LauncherError::Io {
        detail: "the home directory is unknown".to_owned(),
    })?;
    let host_dirs = HostDirs::from_host(&home);
    let state_dir = run_state_dir_in(&root, &project, &run_id);

    // Before the lock, so a host that cannot sandbox writes nothing.
    let caps = detect();
    let posture = decide(&caps, opts.unsandboxed)?;
    if matches!(posture, Posture::BwrapScope) && host_routes_https_through_a_proxy() {
        // Warn, do not chain.
        eprintln!("{HOST_PROXY_WARNING}");
    }
    let gateway = gateway_vars_set(|name| std::env::var_os(name));
    if !gateway.is_empty() {
        eprintln!("{}", gateway_warning(&gateway));
    }
    // A run with used-up caps is refused before anything is written, the lock file included.
    check_caps_left(&run_dir, &opts.limits)?;

    // Nothing below writes before the run lock.
    let lock = acquire_at_with_retry(
        &run_lock_path(&run_dir),
        &run_id,
        std::process::id(),
        ACQUIRE_RETRY_BUDGET,
    )
    .map_err(|e| match e {
        LockError::Unavailable { detail } => LauncherError::Io {
            detail: format!("run lock: {detail}"),
        },
        held => LauncherError::Locked {
            detail: held.to_string(),
        },
    })?;

    // Registered before `begin_launch`, so a signal sent once the lock is held is never lost.
    let user_stop = Arc::new(AtomicBool::new(false));
    install_signal_handlers(&user_stop)?;

    // Both lock files exist from here on: bwrap masks them with /dev/null.
    ensure_lock_file(&direction_lock_path(&run_dir))
        .map_err(|e| io_error("create DIRECTION.lock", e))?;
    if let Err(e) = sweep_stale_temps(&run_dir, STALE_TEMP_AGE) {
        eprintln!("driver launch: could not sweep stale temps: {e}");
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state_dir)
        .map_err(|e| io_error(&format!("create {}", state_dir.display()), e))?;
    // Held until this function returns, the push at the end included.
    let _at_work = across_runs::hold_at_work(&root, &project, &run_id)
        .inspect_err(|e| {
            eprintln!(
                "driver launch: warning: the lock that says this run is at work is not held \
                 outside the project ({e}); the lock in the run's folder says it alone"
            );
        })
        .ok();

    let sock = socket_path(&run_id, &run_dir)?;
    let session = Session::start(&run_dir, &project, lock, &sock)?;

    let config_dir = state_dir.join("claude-config");
    // A missing path is refused here. A binary under the driven project is copied out, so hooks and
    // bridge never execute the project's writable one.
    let binary =
        match resolve_current_exe().and_then(|exe| snapshot_exe(&exe, &project, &config_dir)) {
            Ok(binary) => binary,
            Err(e) => {
                session.close();
                return Err(io_error("locate or snapshot this binary", e));
            }
        };
    let egress_sock = egress::socket_path_for(&sock, &run_dir);
    // Once per launch; every relaunch reuses them.
    let home_setup = match HomeSetup::for_host_with(&host_dirs, &binary, caps.overlay, &state_dir) {
        Ok(setup) => setup,
        Err(e) => {
            session.close();
            return Err(io_error("derive the sandbox's $HOME allowlist", e));
        }
    };
    if matches!(posture, Posture::BwrapScope) {
        if let Some(notice) = home_setup.dangling_notice(&home) {
            eprintln!("{notice}");
        }
        if let Some(notice) = home_setup.hidden_notice() {
            eprintln!("driver launch: {notice}");
        }
    }
    let seeded = seed(&SeedSpec {
        config_dir: config_dir.clone(),
        host_claude_dir: host_dirs.claude_root.clone(),
        host_home: home.clone(),
        binary: binary.clone(),
        run_dir: run_dir.clone(),
        socket: sock.clone(),
        managed: matches!(posture, Posture::BwrapScope),
        host_managed_dir: PathBuf::from(HOST_MANAGED_DIR),
        keep_roots: home_setup.keep_roots.clone(),
    });
    if let Err(e) = seeded {
        session.close();
        return Err(io_error("seed the per-run config directory", e));
    }

    // What the checkout is compared with after the run: as it is before any driver of this
    // run exists.
    let begun = across_runs::begin(&root, &project, &run_id);
    report_begun(&begun, &opts.alias, &run_id);

    // Pin the push mirror and record the start branch and commit before any sandbox exists.
    record_push_basis(&session, &project, &root);

    // Installed before the first spawn, so no dispatch meets the default allow-all gate.
    let tripped = new_tripped();
    lock_store(&session.store)
        .set_gate(CapGate::new(opts.limits.clone(), Tripped::clone(&tripped)).into_gate());

    let ctx = LaunchContext {
        opts,
        template: resolved.template.into_owned(),
        prompt_version: resolved.version,
        token,
        project,
        run_dir,
        run_id,
        state_dir,
        config_dir,
        sock,
        egress_sock,
        binary,
        host_dirs,
        home_setup,
        driver_root: root,
        user_stop,
        posture,
        overlay: caps.overlay,
        tripped,
    };
    let mut session = session;
    let mut ctx = ctx;
    loop {
        match run_one_launch(&mut session, &mut ctx) {
            Ok(AfterLaunch::Relaunch) => {}
            Ok(AfterLaunch::Finished) => {
                // Without this proof the run stays on the list of those that were not compared,
                // and the push refuses by itself.
                let is_over =
                    scope::units_of_driver_run(&ctx.run_dir).and_then(|units| scope::end(&units));
                if let Err(why) = is_over {
                    eprintln!("driver launch: warning: {why}");
                } else if let Err(e) =
                    across_runs::settle(&ctx.driver_root, &ctx.project, &ctx.run_id)
                {
                    eprintln!(
                        "driver launch: could not record the state of the project after the run \
                         ({e}); the next launch does it"
                    );
                }
                // With the lock still held and the final status on record.
                push_at_run_end(&session, &ctx);
                return Ok(session.close());
            }
            Err(e) => {
                session.close();
                return Err(e);
            }
        }
    }
}

/// Say what [`across_runs::begin`] could not do. Neither ends the launch.
fn report_begun(begun: &Begun, alias: &str, run_id: &str) {
    if let Some(why) = &begun.unusable {
        eprintln!(
            "driver launch: warning: the record of what driver runs left changed in this project \
             cannot be used ({why}). The run goes on. Until you accept what is there now, no hook \
             of the project starts when a one-off run is landed. Once this run is finished, look \
             at the project's git files, then accept them with `gsd-meta-manager driver push \
             {alias} {run_id} --ack-planted`"
        );
    }
    if let Err(e) = &begun.baseline {
        eprintln!(
            "driver launch: warning: the state of the project at launch could not be saved ({e}); \
             the planted-file check has nothing to compare this run with"
        );
    }
}

/// Pushes once, under the run lock, when the run ends `done`, `parked` or `stopped`; never after
/// `crashed` or `stalled`. A refused or failed push changes nothing, and `driver push` can be run
/// again.
fn push_at_run_end(session: &Session, ctx: &LaunchContext) {
    let finished = matches!(
        lock_store(&session.store).state().status,
        RunStatus::Done | RunStatus::Parked | RunStatus::Stopped
    );
    if !finished {
        return;
    }
    let push_ctx = push::PushContext {
        project: ctx.project.clone(),
        alias: ctx.opts.alias.clone(),
        run_id: ctx.run_id.clone(),
        driver_root: ctx.driver_root.clone(),
        open_pr: ctx.opts.open_pr,
        policy: ctx.opts.pr_policy.clone(),
    };
    let outcome = push::push_run(&push_ctx, &mut lock_store(&session.store));
    // A run with nothing new to send is the ordinary case; say nothing.
    if !matches!(
        outcome,
        push::PushOutcome::NothingToPush | push::PushOutcome::AlreadyPushed
    ) {
        eprintln!("driver launch: push: {outcome}");
    }
}

/// Records `launch_branch` and `launch_start_sha` at the first launch only (by launch count, not
/// the keys), so a later one never takes the driver's leftovers as the start. Unset keys make the
/// push refuse. git is asked only when the git data is the project's own.
fn record_push_basis(session: &Session, project: &Path, root: &Path) {
    let has_git_data = fs::symlink_metadata(project.join(".git")).is_ok();
    if let Err(why) = own_project_data(root, project) {
        if has_git_data {
            let mut store = lock_store(&session.store);
            if store.state().launches == 0 {
                if let Err(e) = store.set_launcher_key(push::KEY_LAUNCH_UNREAD, Value::Bool(true)) {
                    eprintln!("driver launch: could not record that git was not asked: {e}");
                }
            }
            // With no branch recorded, only a launch that can ask git records one.
            let is_recorded = store.state().extra.contains_key(push::KEY_LAUNCH_BRANCH);
            let relaunch = if is_recorded {
                ""
            } else {
                " and the run is launched again"
            };
            eprintln!(
                "driver launch: warning: {why}. The run goes on, but it cannot be pushed until \
                 that is done{relaunch}"
            );
            return;
        }
    }
    if let Err(e) = push::prepare_mirror(root, project) {
        eprintln!("driver launch: the push mirror is unavailable ({e}); a push of this run will be refused");
    }
    let (recorded, is_late) = {
        let store = lock_store(&session.store);
        let state = store.state();
        let was_unread = state.extra.contains_key(push::KEY_LAUNCH_UNREAD);
        let is_late = state.launches > 0;
        let recorded = if is_late {
            !was_unread || state.extra.contains_key(push::KEY_LAUNCH_BRANCH)
        } else {
            state.extra.contains_key(push::KEY_LAUNCH_START_SHA)
        };
        (recorded, is_late)
    };
    if recorded {
        return;
    }
    let (branch, sha) = match push::current_branch_and_sha(project) {
        Some((branch, sha)) => (branch, (!is_late).then_some(sha)),
        None => (push::unborn_branch(project), None),
    };
    let mut store = lock_store(&session.store);
    if let Some(branch) = branch {
        if let Err(e) = store.set_launcher_key(push::KEY_LAUNCH_BRANCH, Value::String(branch)) {
            eprintln!("driver launch: could not record the launch branch: {e}");
        }
    }
    if let Some(sha) = sha {
        if let Err(e) = store.set_launcher_key(push::KEY_LAUNCH_START_SHA, Value::String(sha)) {
            eprintln!("driver launch: could not record the launch commit: {e}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AfterLaunch {
    /// The driver ended its context (`fresh-exit`): start the next launch under
    /// the same lock.
    Relaunch,
    /// The run is over; the caller closes the session.
    Finished,
}

/// An `Err` leaves the session open for the caller; the failed verdict is already recorded where
/// possible.
fn run_one_launch(
    session: &mut Session,
    ctx: &mut LaunchContext,
) -> Result<AfterLaunch, LauncherError> {
    if ctx.user_stop.load(Ordering::SeqCst) {
        // Asked to stop before this launch began (or between two): start nothing.
        session.stop_serving();
        record_user_stop(session, None)?;
        return Ok(AfterLaunch::Finished);
    }
    let n = lock_store(&session.store)
        .state()
        .launches
        .saturating_add(1);
    let unit = scope_unit_name(&ctx.run_id, &hash8(&ctx.run_dir), n);
    let scope = format!("{unit}.scope");

    // A relaunch with nothing left of the cap is the cap tripping between launches.
    let prior_active = active_seconds(lock_store(&session.store).state());
    let remaining = wall_clock_remaining(ctx.opts.limits.wall_clock_min, prior_active);
    if exhausted(remaining) {
        let limit = ctx.opts.limits.wall_clock_min.unwrap_or(0.0);
        return trip_between_launches(
            session,
            ctx,
            "wall_clock_min",
            &display_minutes(prior_active).to_string(),
            &limit.to_string(),
        );
    }
    let stranded = stranded_by_dispatches(
        &ctx.run_dir,
        lock_store(&session.store).state(),
        &ctx.opts.limits,
    );
    if let Some((used, limit)) = stranded {
        return trip_between_launches(
            session,
            ctx,
            "dispatches",
            &used.to_string(),
            &limit.to_string(),
        );
    }

    // A degraded launch has no scope to name.
    let scope_unit = match ctx.posture {
        Posture::BwrapScope => Some(scope.clone()),
        Posture::Degraded { .. } => None,
    };
    lock_store(&session.store).begin_launch(LaunchSpec {
        launcher_mode: ctx.posture.as_str().to_owned(),
        limits: ctx.opts.limits.clone(),
        driver: Some(DriverSpec {
            model: Some(ctx.opts.model.clone()),
            mode: "headless".to_owned(),
        }),
        scope_unit,
        sandbox: Some(ctx.posture.as_str().to_owned()),
        sandbox_missing: ctx.posture.missing().to_vec(),
        prompt_version: Some(ctx.prompt_version.clone()),
    })?;
    // On record before the driver exists.
    lock_store(&session.store).record_launch_posture(&launch_posture(ctx))?;

    let budget = Budget {
        prior_active,
        remaining,
    };
    match supervise(session, ctx, n, &unit, &scope, &budget) {
        Ok(exited) => {
            // Every posture: detection is host side.
            record_planted(session, ctx);
            record_inference_requests(session, ctx, &exited);
            finish_launch(session, ctx, &exited)
        }
        Err(e) => {
            // No request writes to the store past this point.
            session.stop_serving();
            if let Err(store_err) = lock_store(&session.store)
                .set_terminal(TerminalStatus::Stopped, "launcher:startup-failed")
            {
                eprintln!("driver launch: could not record the failed start: {store_err}");
            }
            Err(e)
        }
    }
}

/// `egress_allow` is absent for a degraded launch; `protections_absent` lists what this launch
/// lacks.
fn launch_posture(ctx: &LaunchContext) -> LaunchPosture {
    LaunchPosture {
        auth: Some(ctx.token.source.posture().to_owned()),
        egress_allow: match ctx.posture {
            Posture::BwrapScope => Some(ctx.opts.egress_allow.clone()),
            Posture::Degraded { .. } => None,
        },
        protections_absent: Some(
            protections_absent(&ctx.posture, ctx.overlay)
                .iter()
                .map(|word| (*word).to_owned())
                .collect(),
        ),
    }
}

/// Records the findings against the baseline as the run's `planted` list (at most
/// [`planted::MAX_RECORDED`] lines). A store error does not change how the launch ends.
fn record_planted(session: &Session, ctx: &LaunchContext) {
    let baseline = planted::load_baseline(&ctx.state_dir).ok().flatten();
    let now = planted::snapshot(&ctx.project);
    let found = planted::findings(baseline.as_ref(), &now, &ctx.project);
    let lines = planted::render_bounded(&found);
    let git_relevant = found.iter().filter(|f| f.is_git_relevant()).count();
    let mut store = lock_store(&session.store);
    let stored: Vec<String> = store
        .state()
        .extra
        .get(EXTRA_PLANTED)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if lines == stored {
        return;
    }
    if let Err(e) = store.set_launcher_list(EXTRA_PLANTED, &lines) {
        eprintln!("driver launch: could not record the planted findings: {e}");
        return;
    }
    if let Err(e) = store.log_launcher_event(
        "planted",
        vec![
            ("findings", Some(found.len().to_string())),
            ("git", Some(git_relevant.to_string())),
        ],
    ) {
        eprintln!("driver launch: could not log the planted findings: {e}");
    }
    if !found.is_empty() {
        eprintln!(
            "driver launch: {} planted finding(s) in the checkout ({git_relevant} git-relevant); inspect them before running git or claude there",
            found.len()
        );
    }
}

/// The stored total plus this launch's count.
fn next_inference_total(state: &RunState, forwarded: u64) -> u64 {
    state
        .extra
        .get(EXTRA_INFERENCE_REQUESTS)
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_add(forwarded)
}

/// A store error does not change how the launch ends.
fn record_inference_requests(session: &Session, ctx: &LaunchContext, exited: &Exited) {
    if !matches!(ctx.posture, Posture::BwrapScope) {
        return;
    }
    let mut store = lock_store(&session.store);
    let total = next_inference_total(store.state(), exited.egress.inference_forwarded);
    if let Err(e) = store.set_launcher_key(EXTRA_INFERENCE_REQUESTS, serde_json::json!(total)) {
        eprintln!("driver launch: could not record the API request count: {e}");
    }
}

/// Whether the launcher's own environment sets an HTTPS proxy (either spelling).
fn host_routes_https_through_a_proxy() -> bool {
    ["HTTPS_PROXY", "https_proxy"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

fn finish_launch(
    session: &mut Session,
    ctx: &mut LaunchContext,
    exited: &Exited,
) -> Result<AfterLaunch, LauncherError> {
    let end = {
        let guard = lock_store(&session.store);
        let state = guard.state();
        let log_text = fs::read_to_string(ctx.run_dir.join(LOG_FILE)).unwrap_or_default();
        LaunchEnd {
            rc: Some(exited.rc),
            // A stop that arrives while the driver is exiting by itself is still the
            // user's stop: nothing relaunches.
            stop_requested: exited.user_stopped || ctx.user_stop.load(Ordering::SeqCst),
            tripped: exited.tripped.clone(),
            status: state.status.clone(),
            ended_by_driver: state.ended_by_driver,
            stream: exited.stream.clone(),
            token_source: ctx.token.source,
            auth_relaunches: auth_relaunches(state),
            outstanding: outstanding_dispatch(&parse_log(&log_text)).map(|(item, _)| item),
        }
    };
    match outcome::decide(&end) {
        // The driver is reaped, so nothing writes before the next `begin_launch` while the socket
        // serves.
        Verdict::FreshRelaunch => {
            lock_store(&session.store).end_launch(Some(exited.rc))?;
            Ok(AfterLaunch::Relaunch)
        }
        Verdict::AuthRelaunch => auth_relaunch(session, ctx, exited, end.auth_relaunches),
        // No request writes to the store past this point.
        Verdict::Keep => {
            session.stop_serving();
            lock_store(&session.store).end_launch(Some(exited.rc))?;
            Ok(AfterLaunch::Finished)
        }
        Verdict::Park(reason) => {
            session.stop_serving();
            record_terminal(session, TerminalStatus::Parked, &reason, Some(exited.rc))?;
            Ok(AfterLaunch::Finished)
        }
        Verdict::Terminal(status, reason) => {
            session.stop_serving();
            record_terminal(session, status, &reason, Some(exited.rc))?;
            Ok(AfterLaunch::Finished)
        }
    }
}

fn auth_relaunches(state: &RunState) -> u32 {
    state
        .extra
        .get(EXTRA_AUTH_RELAUNCHES)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

/// The token is re-read first, so an unusable one parks the run without an `auth-relaunch` line.
fn auth_relaunch(
    session: &mut Session,
    ctx: &mut LaunchContext,
    exited: &Exited,
    made: u32,
) -> Result<AfterLaunch, LauncherError> {
    match host_access_token(&ctx.host_dirs.claude_root, Utc::now()) {
        Ok(token) => {
            ctx.token = token;
            let attempt = made.saturating_add(1);
            let mut store = lock_store(&session.store);
            store.end_launch(Some(exited.rc))?;
            store.log_launcher_event(
                "auth-relaunch",
                vec![
                    ("attempt", Some(attempt.to_string())),
                    ("source", Some("host".to_owned())),
                ],
            )?;
            store.set_launcher_key(EXTRA_AUTH_RELAUNCHES, serde_json::json!(attempt))?;
            Ok(AfterLaunch::Relaunch)
        }
        Err(e) => {
            let reason = match e {
                AuthError::Expiring { .. } => {
                    "auth: host token has expired or expires within 5 minutes; refresh the \
                     host login"
                        .to_owned()
                }
                other => format!("auth: {other}"),
            };
            session.stop_serving();
            record_terminal(session, TerminalStatus::Parked, &reason, Some(exited.rc))?;
            Ok(AfterLaunch::Finished)
        }
    }
}

struct Budget {
    prior_active: f64,
    /// `None` without a wall-clock cap.
    remaining: Option<f64>,
}

/// `0` when absent, negative or not finite.
fn active_seconds(state: &RunState) -> f64 {
    state
        .extra
        .get(EXTRA_ACTIVE_SECONDS)
        .and_then(Value::as_f64)
        .filter(|secs| secs.is_finite() && *secs > 0.0)
        .unwrap_or(0.0)
}

/// May be zero, negative or NaN: a caller refuses on `is_nan() || <= 0`.
fn wall_clock_remaining(limit_min: Option<f64>, prior_active: f64) -> Option<f64> {
    limit_min.map(|minutes| minutes * 60.0 - prior_active)
}

fn exhausted(remaining: Option<f64>) -> bool {
    remaining.is_some_and(|left| left.is_nan() || left <= 0.0)
}

/// Rounded up, plus [`RUNTIME_MAX_GRACE_S`].
pub(crate) fn runtime_max_sec(remaining: f64) -> u64 {
    // `as` saturates, and a NaN is 0.
    (remaining.ceil() as u64).saturating_add(RUNTIME_MAX_GRACE_S)
}

/// Display only (one decimal, half away from zero); the cap compares unrounded seconds.
fn display_minutes(active_secs: f64) -> f64 {
    (active_secs / 60.0 * 10.0).round() / 10.0
}

/// Refuses before any write when the wall clock is used up, or dispatches are and one is needed
/// ([`needs_a_dispatch`]), so a closable run passes. Reads `state.json` without lock or store.
pub(crate) fn check_caps_left(run_dir: &Path, limits: &CapLimits) -> Result<(), LauncherError> {
    // Guarded read: a FIFO or symlink counts as nothing used, and the store's open then refuses it.
    let state = read_run_file_capped(&run_dir.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RunState>(&bytes).ok())
        .unwrap_or_default();
    let active = active_seconds(&state);
    if let Some(minutes) = limits.wall_clock_min {
        if exhausted(wall_clock_remaining(Some(minutes), active)) {
            return Err(LauncherError::CapExhausted {
                cap: SpentCap::Minutes,
                detail: format!(
                    "the run has used {} of its {minutes} active wall-clock minutes",
                    display_minutes(active)
                ),
            });
        }
    }
    if let Some((used, limit)) = dispatches_used_up(&state, limits) {
        if needs_a_dispatch(run_dir, &state) != Some(false) {
            return Err(LauncherError::CapExhausted {
                cap: SpentCap::Dispatches,
                detail: format!("the run has used {used} of its {limit} dispatches"),
            });
        }
    }
    Ok(())
}

/// The same comparison as `gate::decide_dispatch`.
fn dispatches_used_up(state: &RunState, limits: &CapLimits) -> Option<(u32, u32)> {
    let used = state.hook_dispatches;
    let limit = limits.dispatches.filter(|limit| used >= *limit)?;
    Some((used, limit))
}

/// `Some(false)` when a driver has work without one (recovering a `running` item, or closing the
/// run); `None` when DIRECTION.md cannot be read.
fn needs_a_dispatch(run_dir: &Path, state: &RunState) -> Option<bool> {
    if state
        .items
        .values()
        .any(|record| record.state == ItemState::Running)
    {
        return Some(false);
    }
    let body = read_run_file_capped(&run_dir.join("DIRECTION.md")).ok()?;
    let is_settled = |id: &str| {
        state
            .items
            .get(id)
            .is_some_and(|record| matches!(record.state, ItemState::Done | ItemState::Parked))
    };
    Some(
        read_items(&String::from_utf8_lossy(&body))
            .iter()
            .any(|item| !item.is_on_hold() && !is_settled(&item.id)),
    )
}

/// Wall clock first, unrounded, one cap only: `wall_clock_min` trips on `active > limit * 60`,
/// `gap_rounds` at `>= limit + 2` (the gate denies at `limit + 1`).
fn decide_trip(
    limits: &CapLimits,
    active_secs: f64,
    worst_gap: u32,
) -> Option<(&'static str, String, String)> {
    if let Some(minutes) = limits.wall_clock_min {
        if active_secs > minutes * 60.0 {
            return Some((
                "wall_clock_min",
                display_minutes(active_secs).to_string(),
                minutes.to_string(),
            ));
        }
    }
    if let Some(gl) = limits.gap_rounds {
        if worst_gap >= gl.saturating_add(2) {
            return Some(("gap_rounds", worst_gap.to_string(), gl.to_string()));
        }
    }
    None
}

fn worst_gap_count(state: &RunState) -> u32 {
    state
        .caps
        .gap_rounds
        .per_phase
        .values()
        .copied()
        .max()
        .unwrap_or(0)
}

/// Trips a cap at most once.
struct CapMonitor {
    limits: CapLimits,
    tripped: Tripped,
    prior_active: f64,
    started: Instant,
    last_persist: Instant,
}

impl CapMonitor {
    fn new(limits: CapLimits, tripped: Tripped, prior_active: f64) -> Self {
        let now = Instant::now();
        CapMonitor {
            limits,
            tripped,
            prior_active,
            started: now,
            last_persist: now,
        }
    }

    /// Earlier launches plus this launch's scope-alive time.
    fn active_seconds(&self) -> f64 {
        self.prior_active + self.started.elapsed().as_secs_f64()
    }

    /// Best effort: the next write retries.
    fn persist(&mut self, session: &Session) {
        let secs = self.active_seconds();
        if let Err(e) = lock_store(&session.store).record_active_seconds(secs) {
            eprintln!("driver launch: could not record the active seconds: {e}");
        }
        self.last_persist = Instant::now();
    }

    /// On a trip the marker goes first (the gate denies at once), then `cap-tripped`; the CALLER
    /// stops the containment. A second trip is a no-op.
    fn after_tick(&mut self, session: &Session) -> Option<String> {
        if self.last_persist.elapsed() >= ACTIVE_PERSIST_EVERY {
            self.persist(session);
        }
        if tripped_cap(&self.tripped).is_some() {
            return None;
        }
        let active = self.active_seconds();
        let worst = worst_gap_count(lock_store(&session.store).state());
        let (cap, used, limit) = decide_trip(&self.limits, active, worst)?;
        if !trip(&self.tripped, cap) {
            return None;
        }
        let mut store = lock_store(&session.store);
        if let Err(e) = store.record_active_seconds(active) {
            eprintln!("driver launch: could not record the active seconds: {e}");
        }
        // The kill is enforced even if the record could not be written.
        if let Err(e) = store.trip_cap(cap, &used, &limit) {
            eprintln!("driver launch: could not record cap-tripped: {e}");
        }
        Some(cap.to_owned())
    }
}

/// A relaunch that finds a cap used up is that cap tripping between two launches:
/// record it, start nothing.
fn trip_between_launches(
    session: &mut Session,
    ctx: &LaunchContext,
    cap: &str,
    used: &str,
    limit: &str,
) -> Result<AfterLaunch, LauncherError> {
    if trip(&ctx.tripped, cap) {
        session.stop_serving();
        lock_store(&session.store).trip_cap(cap, used, limit)?;
    }
    Ok(AfterLaunch::Finished)
}

/// Set when the next launch could only park the rest: all dispatches used and one needed. `None`
/// leaves it to the driver.
fn stranded_by_dispatches(
    run_dir: &Path,
    state: &RunState,
    limits: &CapLimits,
) -> Option<(u32, u32)> {
    let used_up = dispatches_used_up(state, limits)?;
    (needs_a_dispatch(run_dir, state) == Some(true)).then_some(used_up)
}

/// Pure. The daemon's working directory is `/`, so paths must be absolute; a `None` cap is left
/// off.
pub fn launch_argv(opts: &LaunchOptions, config: Option<&Path>) -> Vec<OsString> {
    let mut argv: Vec<OsString> = Vec::new();
    if let Some(config) = config {
        argv.push("--config".into());
        argv.push(config.as_os_str().to_owned());
    }
    argv.extend(["driver", "launch"].map(OsString::from));
    argv.push(opts.project.as_os_str().to_owned());
    argv.push(OsString::from(&opts.run_id));
    if let Some(prompt_file) = &opts.prompt_file {
        argv.push("--prompt-file".into());
        argv.push(prompt_file.as_os_str().to_owned());
    }
    argv.extend(["--model".into(), OsString::from(&opts.model)]);
    argv.extend(["--loop-mode".into(), opts.loop_mode.as_str().into()]);
    argv.extend([
        "--max-budget-usd".into(),
        opts.max_budget_usd.to_string().into(),
    ]);
    if let Some(dispatches) = opts.limits.dispatches {
        argv.extend(["--cap-dispatches".into(), dispatches.to_string().into()]);
    }
    if let Some(minutes) = opts.limits.wall_clock_min {
        argv.extend(["--cap-minutes".into(), minutes.to_string().into()]);
    }
    if let Some(rounds) = opts.limits.gap_rounds {
        argv.extend(["--cap-gap-rounds".into(), rounds.to_string().into()]);
    }
    if opts.unsandboxed {
        argv.push("--unsandboxed".into());
    }
    argv.extend(["--foreground", "--daemon-child"].map(OsString::from));
    argv
}

/// `<driver-root>/<hash8(project)>/<run-id>/launcher.log`.
pub fn detached_log_path(project: &Path, run_id: &str) -> Result<PathBuf, LauncherError> {
    let root = driver_root().ok_or_else(|| LauncherError::Io {
        detail: "no per-user data directory is available for the launcher state".to_owned(),
    })?;
    let project = fs::canonicalize(project)
        .map_err(|e| io_error(&format!("project {}", project.display()), e))?;
    Ok(run_state_dir_in(&root, &project, run_id).join("launcher.log"))
}

/// The last [`DETACH_LOG_LINES`] lines `launcher.log` gained past `offset`.
pub(crate) fn log_tail(path: &Path, offset: u64) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(bytes.len());
    let text = String::from_utf8_lossy(&bytes[start..]);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(DETACH_LOG_LINES)..].join("\n")
}

/// Re-executes with [`launch_argv`] and waits until the daemon holds the run lock; exit 0 before
/// that is success. Past [`DETACH_BUDGET`] it is killed (no run is lost). Liveness is the lock; the
/// pid is only compared.
pub fn launch_detached(opts: &LaunchOptions, config: Option<&Path>) -> Result<u32, LauncherError> {
    if !valid_run_id(&opts.run_id) {
        return Err(LauncherError::InvalidRun {
            detail: format!("run id {:?} is not a plain run id", opts.run_id),
        });
    }
    let requested = opts.project.join(DRIVERS_REL).join(&opts.run_id);
    let (run_dir, run_id) = validate_run_dir(&opts.project, &requested)?;
    // In the caller's terminal, before a state directory, a log or a daemon.
    preflight_direction(&run_dir)?;
    let project = fs::canonicalize(&opts.project)
        .map_err(|e| io_error(&format!("project {}", opts.project.display()), e))?;
    if !opts.unsandboxed {
        check_git_dir(&project)?;
    }
    check_limits(opts)?;
    // The daemon's working directory is `/`: make the prompt file absolute and check it here, so
    // the daemon records the same version.
    let prompt_file = match &opts.prompt_file {
        None => None,
        Some(given) => {
            let canonical = fs::canonicalize(given)
                .map_err(|e| io_error(&format!("prompt file {}", given.display()), e))?;
            if !canonical.is_file() {
                return Err(io_error(
                    &format!("prompt file {}", canonical.display()),
                    "not a regular file",
                ));
            }
            Some(canonical)
        }
    };
    let absolute = LaunchOptions {
        project,
        prompt_file,
        ..opts.clone()
    };
    let (resolved, source) = resolve_prompt(&absolute)?;
    check_prompt(
        &resolved.template,
        &source,
        &run_dir,
        &absolute.project,
        opts.loop_mode.as_str(),
    )?;
    let config = config
        .map(std::path::absolute)
        .transpose()
        .map_err(|e| io_error("resolve --config", e))?;

    // Refuse in the caller's terminal before anything is created; the daemon decides again.
    decide(&detect(), opts.unsandboxed)?;
    check_caps_left(&run_dir, &opts.limits)?;

    let log_path = detached_log_path(&absolute.project, &run_id)?;
    let state_dir = log_path.parent().ok_or_else(|| LauncherError::Io {
        detail: "the launcher log has no directory".to_owned(),
    })?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(state_dir)
        .map_err(|e| io_error(&format!("create {}", state_dir.display()), e))?;
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_path)
        .map_err(|e| io_error(&format!("open {}", log_path.display()), e))?;
    let offset = log.metadata().map(|m| m.len()).unwrap_or(0);

    let argv = launch_argv(&absolute, config.as_deref());
    let mut child = respawn_detached(&argv, log).map_err(|e| LauncherError::Spawn {
        detail: format!("the detached launcher: {e}"),
    })?;

    let lock_path = run_lock_path(&run_dir);
    let deadline = Instant::now() + DETACH_BUDGET;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(child.id()),
            Ok(Some(status)) => {
                return Err(LauncherError::DaemonExited {
                    code: status.code().unwrap_or(1),
                    detail: log_tail(&log_path, offset),
                });
            }
            Ok(None) => {}
            Err(e) => return Err(io_error("wait for the detached launcher", e)),
        }
        if probe_at(&lock_path) == LockProbe::Held
            && read_holder_at(&lock_path).is_some_and(|h| h.pgid == child.id())
        {
            return Ok(child.id());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(LauncherError::Io {
                detail: format!(
                    "the detached launcher did not take the run lock within {}s:\n{}",
                    DETACH_BUDGET.as_secs(),
                    log_tail(&log_path, offset)
                ),
            });
        }
        std::thread::sleep(DETACH_POLL);
    }
}

fn supervise(
    session: &Session,
    ctx: &LaunchContext,
    n: u32,
    unit: &str,
    scope: &str,
    budget: &Budget,
) -> Result<Exited, LauncherError> {
    let paths = LaunchPaths {
        project: ctx.project.clone(),
        run_dir: ctx.run_dir.clone(),
        config_dir: ctx.config_dir.clone(),
        socket: ctx.sock.clone(),
        egress_socket: ctx.egress_sock.clone(),
    };
    let prompt = render_prompt(
        &ctx.template,
        &ctx.run_dir,
        &ctx.project,
        ctx.opts.loop_mode.as_str(),
    );
    let driver_argv = claude_argv(&prompt, &ctx.opts.model, ctx.opts.max_budget_usd);
    // A sandboxed launch keeps its token in a launcher-side egress server behind the bridge; the
    // guard stops it on every return path.
    let egress_guard = match ctx.posture {
        Posture::BwrapScope => Some(EgressGuard::start(ctx)?),
        Posture::Degraded { .. } => None,
    };
    // The degraded driver is `claude` itself, with none of the sandbox isolation.
    let argv = match ctx.posture {
        Posture::BwrapScope => {
            let spec = SandboxSpec::from_host_with(paths, &ctx.host_dirs, &ctx.home_setup);
            // A degraded launch has no backstop.
            let runtime_max = budget.remaining.map(runtime_max_sec);
            let bridged = bridged_command(&ctx.binary, BRIDGE_PORT, &ctx.egress_sock, &driver_argv);
            let masks = sandbox_dir_masks(&ctx.host_dirs);
            systemd_run_argv(
                unit,
                runtime_max,
                &bwrap_argv_masking(&spec, RunDirMode::DriverReadOnly, &masks, &bridged),
            )
        }
        Posture::Degraded { .. } => driver_argv,
    };

    let host_path = std::env::var_os("PATH");
    let path = match ctx.posture {
        Posture::BwrapScope => ctx.home_setup.clone(),
        // Nothing is hidden from a degraded driver.
        Posture::Degraded { .. } => HomeSetup::default(),
    }
    .child_path(&ctx.config_dir.join("bin"), host_path.as_deref());
    let mut sets: Vec<(&str, std::ffi::OsString)> = vec![
        ("CLAUDE_CONFIG_DIR", ctx.config_dir.clone().into_os_string()),
        ("DRIVERCTL_SOCK", ctx.sock.clone().into_os_string()),
        // Read by the master prompt, not this crate: the driver's scripts must not try to take the
        // run lock.
        ("DRIVER_LOCK_HELD", "1".into()),
        ("PATH", path),
    ];
    sets.extend(common_env_sets());
    match ctx.posture {
        // The sandbox holds only a dummy token and the bridge URL; the real one stays unreadable in
        // the egress server.
        Posture::BwrapScope => sets.extend(egress_env_sets(BRIDGE_PORT)),
        // The degraded driver has no proxy to hide the token behind.
        Posture::Degraded { .. } => {
            sets.push(("CLAUDE_CODE_OAUTH_TOKEN", ctx.token.value.clone().into()));
        }
    }
    let env = child_env(std::env::vars_os(), &sets);
    drop(sets);

    let out_path = ctx.state_dir.join(format!("launch-{n}.jsonl"));
    let out = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&out_path)
        .map_err(|e| io_error(&format!("create {}", out_path.display()), e))?;

    let (mut child, capture) =
        spawn_launch_child(&argv, &env, &ctx.project, out).map_err(|e| LauncherError::Spawn {
            detail: format!(
                "{}: {e}",
                match ctx.posture {
                    Posture::BwrapScope => "systemd-run",
                    Posture::Degraded { .. } => "claude",
                }
            ),
        })?;
    drop(env);

    let containment = match ctx.posture {
        Posture::BwrapScope => Containment::Scope {
            unit: scope.to_owned(),
        },
        // `spawn_launch_child` made the child a group leader: its pid is the pgid.
        Posture::Degraded { .. } => Containment::Group { pgid: child.id() },
    };
    let mut monitor = CapMonitor::new(
        ctx.opts.limits.clone(),
        Tripped::clone(&ctx.tripped),
        budget.prior_active,
    );
    let Waited {
        status,
        user_stopped,
        tripped,
    } = wait_ticking(
        session,
        &mut child,
        &ctx.project,
        &ctx.user_stop,
        &containment,
        &mut monitor,
    )?;
    // One last look: a verification written just before the exit still counts.
    tick_once(&session.store, &ctx.project);
    monitor.persist(session);

    // A degraded run has no other containment; a user stop or cap kill has already stopped it.
    if !user_stopped && tripped.is_none() {
        containment.stop_leftovers();
    }
    let egress = egress_guard.map(EgressGuard::finish).unwrap_or_default();
    // Flush the redacted output before the file is read; a leftover holding the pipe cannot hang
    // the launcher (on timeout it reads what is on disk).
    capture.finish(CAPTURE_FINISH_BUDGET);

    let rc = status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(-1);
    Ok(Exited {
        rc,
        stream: summarize_stream_file(&out_path, Utc::now()),
        user_stopped,
        tripped: tripped.or_else(|| tripped_cap(&ctx.tripped)),
        egress,
    })
}

/// Token and allowlist stay launcher-side; dropping the guard stops the server and removes the
/// socket.
pub(crate) struct EgressGuard {
    handle: Option<EgressHandle>,
    sock: PathBuf,
}

impl EgressGuard {
    /// The run lock is held, so a stale socket is replaced.
    fn start(ctx: &LaunchContext) -> Result<Self, LauncherError> {
        let token = match ctx.token.source {
            TokenSource::Stored => TokenProvider::Static(ctx.token.value.clone()),
            TokenSource::Host => TokenProvider::Host {
                claude_dir: ctx.host_dirs.claude_root.clone(),
                initial: ctx.token.value.clone(),
            },
        };
        Self::start_with(
            &ctx.egress_sock,
            token,
            ctx.opts.egress_allow.clone(),
            Upstream::Tls {
                host: INFERENCE_HOST.to_owned(),
                port: 443,
            },
            ctx.state_dir.join(EGRESS_LOG),
        )
    }

    /// The run's lock must be held. Shared with one-off runs.
    pub(crate) fn start_with(
        sock: &Path,
        token: TokenProvider,
        allow_hosts: Vec<String>,
        upstream: Upstream,
        log_path: PathBuf,
    ) -> Result<Self, LauncherError> {
        let listener = bind_run_socket(sock).map_err(|e| io_error("bind the egress socket", e))?;
        // Declared before the server starts so a failed start still removes the file.
        let mut guard = EgressGuard {
            handle: None,
            sock: sock.to_owned(),
        };
        let handle = EgressServer::start(
            listener,
            EgressSpec {
                allow_hosts,
                token,
                upstream,
                log_path,
            },
        )
        .map_err(|e| io_error("start the egress server", e))?;
        guard.handle = Some(handle);
        Ok(guard)
    }

    pub(crate) fn finish(mut self) -> EgressStats {
        self.handle
            .take()
            .map(EgressHandle::stop)
            .unwrap_or_default()
    }
}

impl Drop for EgressGuard {
    fn drop(&mut self) {
        // The handle (when still held) stops the server as it drops; the socket file
        // is removed best effort either way.
        self.handle.take();
        let _ = fs::remove_file(&self.sock);
    }
}

fn wait_ticking(
    session: &Session,
    child: &mut Child,
    project: &Path,
    user_stop: &AtomicBool,
    containment: &Containment,
    monitor: &mut CapMonitor,
) -> Result<Waited, LauncherError> {
    loop {
        let slice_started = Instant::now();
        while slice_started.elapsed() < TICK {
            if user_stop.load(Ordering::SeqCst) {
                containment.stop(child);
                return match child.wait() {
                    Ok(status) => Ok(Waited {
                        status,
                        user_stopped: true,
                        tripped: None,
                    }),
                    Err(e) => Err(io_error("wait for the stopped driver", e)),
                };
            }
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ok(Waited {
                        status,
                        user_stopped: false,
                        tripped: None,
                    })
                }
                Ok(None) => std::thread::sleep(CHILD_POLL),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(io_error("wait for the driver", e));
                }
            }
        }
        tick_once(&session.store, project);
        // The trip is committed (the gate denies) before the containment is stopped.
        if let Some(cap) = monitor.after_tick(session) {
            containment.stop(child);
            return match child.wait() {
                Ok(status) => Ok(Waited {
                    status,
                    user_stopped: false,
                    tripped: Some(cap),
                }),
                Err(e) => Err(io_error("wait for the capped driver", e)),
            };
        }
    }
}

/// For a stop that arrives before a launch began.
fn record_user_stop(session: &Session, rc: Option<i32>) -> Result<(), LauncherError> {
    record_terminal(session, TerminalStatus::Stopped, "stop:user", rc)
}

/// A terminal status the driver recorded (`RUN end`) is kept.
fn record_terminal(
    session: &Session,
    status: TerminalStatus,
    reason: &str,
    rc: Option<i32>,
) -> Result<(), LauncherError> {
    let mut store = lock_store(&session.store);
    if store.set_terminal(status, reason)? == TerminalOutcome::KeptDriverEnd {
        store.end_launch(rc)?;
    }
    Ok(())
}

fn skip_line(reader: &mut impl BufRead) {
    loop {
        let (consumed, found) = match reader.fill_buf() {
            Ok([]) | Err(_) => return,
            Ok(buf) => match buf.iter().position(|b| *b == b'\n') {
                Some(at) => (at + 1, true),
                None => (buf.len(), false),
            },
        };
        reader.consume(consumed);
        if found {
            return;
        }
    }
}

/// Bounded per line (over [`MAX_STREAM_LINE`] is skipped), as the model's process writes the file.
/// Unreadable gives an empty summary.
pub(crate) fn summarize_stream_file(path: &Path, now: chrono::DateTime<Utc>) -> StreamSummary {
    let mut acc = StreamAccumulator::default();
    let Ok(file) = fs::File::open(path) else {
        return acc.into_summary(now);
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = Vec::new();
    loop {
        line.clear();
        let Ok(read) = reader
            .by_ref()
            .take(MAX_STREAM_LINE)
            .read_until(b'\n', &mut line)
        else {
            break;
        };
        if read == 0 {
            break;
        }
        if !line.ends_with(b"\n") && read as u64 >= MAX_STREAM_LINE {
            skip_line(&mut reader);
            continue;
        }
        if let Ok(text) = std::str::from_utf8(&line) {
            acc.push(text);
        }
    }
    acc.into_summary(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result_ok(path: &Path) -> bool {
        summarize_stream_file(path, Utc::now()).result_ok()
    }

    #[test]
    fn a_used_up_dispatch_cap_strands_only_items_that_need_a_dispatch() {
        let dir = tempfile::TempDir::new().unwrap();
        let limits = |dispatches| CapLimits {
            dispatches,
            ..CapLimits::default()
        };
        let state = |items: &[(&str, ItemState)]| {
            let mut state = RunState {
                hook_dispatches: 3,
                ..RunState::default()
            };
            for (id, item) in items {
                state.items.entry((*id).to_owned()).or_default().state = *item;
            }
            state
        };
        let first_done = state(&[("I-01", ItemState::Done)]);
        assert_eq!(
            stranded_by_dispatches(dir.path(), &first_done, &limits(Some(3))),
            None,
            "without DIRECTION.md no item is known to be open"
        );

        let write = |hold: &str| {
            fs::write(
                dir.path().join("DIRECTION.md"),
                format!(
                    "## Items\n\n### I-01 One\n\n- hold: false\n\n### I-02 Two\n\n- hold: {hold}\n"
                ),
            )
            .unwrap();
        };
        write("false");
        let stranded =
            |state: &RunState, limit| stranded_by_dispatches(dir.path(), state, &limits(limit));
        assert_eq!(stranded(&first_done, Some(3)), Some((3, 3)));
        assert_eq!(stranded(&first_done, Some(2)), Some((3, 2)));
        assert_eq!(stranded(&first_done, Some(4)), None, "one dispatch is left");
        assert_eq!(stranded(&first_done, None), None, "no cap");
        let running = state(&[("I-01", ItemState::Done), ("I-02", ItemState::Running)]);
        assert_eq!(stranded(&running, Some(3)), None, "I-02 needs its recovery");
        let settled = state(&[("I-01", ItemState::Done), ("I-02", ItemState::Parked)]);
        assert_eq!(stranded(&settled, Some(3)), None, "the driver ends the run");
        write("true");
        assert_eq!(stranded(&first_done, Some(3)), None, "I-02 is on hold");
    }

    /// The used-up caps check reads `state.json` before the run lock exists, so a FIFO there must
    /// not hang the launch.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_check_of_the_used_up_caps_does_not_block_on_a_fifo_state_json() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let dir = tempfile::TempDir::new().unwrap();
        mkfifo(&dir.path().join(STATE_FILE));
        let run_dir = dir.path().to_owned();

        let outcome = within_5s(move || {
            check_caps_left(
                &run_dir,
                &CapLimits {
                    dispatches: Some(10),
                    wall_clock_min: Some(60.0),
                    ..CapLimits::default()
                },
            )
            .map_err(|e| e.to_string())
        });

        assert_eq!(
            outcome,
            Ok(()),
            "a refused state.json counts as nothing used"
        );
    }

    #[test]
    fn only_a_git_directory_inside_the_project_can_be_sandboxed() {
        let tmp = tempfile::TempDir::new().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        fs::create_dir(base.join("sibling")).unwrap();
        let project = |name: &str| {
            let dir = base.join(name);
            fs::create_dir(&dir).unwrap();
            dir
        };
        let with_gitfile = |name: &str, text: &str| {
            let dir = project(name);
            fs::write(dir.join(".git"), text).unwrap();
            dir
        };

        let plain = project("plain");
        assert_eq!(check_git_dir(&plain), Ok(()), "no .git");
        fs::create_dir(plain.join(".git")).unwrap();
        assert_eq!(check_git_dir(&plain), Ok(()), "a .git directory");
        let bare = with_gitfile("bare", "gitdir: ./.bare\n");
        fs::create_dir(bare.join(".bare")).unwrap();
        assert_eq!(check_git_dir(&bare), Ok(()), "a git directory inside");

        let linked = project("linked");
        std::os::unix::fs::symlink(base.join("sibling"), linked.join(".git")).unwrap();
        for (refused, why) in [
            (with_gitfile("submodule", "gitdir: ../sibling\n"), "outside"),
            (linked, "outside"),
            (
                with_gitfile("missing", "gitdir: ./gone\n"),
                "cannot be found",
            ),
            (with_gitfile("other", "something else\n"), "cannot be found"),
            (with_gitfile("file", "gitdir: ./.git\n"), "no git directory"),
        ] {
            match check_git_dir(&refused) {
                Err(LauncherError::InvalidRun { detail }) => {
                    assert!(detail.contains(why), "{}: {detail}", refused.display());
                    assert!(detail.contains("git directory"), "{detail}");
                    assert!(detail.contains("clone"), "{detail}");
                    assert!(detail.len() < 300, "the TUI cuts it: {detail}");
                }
                other => panic!("{}: {other:?}", refused.display()),
            }
        }
    }

    fn stream(lines: &[&str]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("launch-1.jsonl");
        fs::write(&path, lines.join("\n")).unwrap();
        (dir, path)
    }

    #[test]
    fn a_gateway_variable_in_effect_is_named_in_the_launch_warning() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            gateway_vars_set(move |name| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| std::ffi::OsString::from(value))
            })
        };
        assert!(env(&[]).is_empty());
        assert_eq!(
            env(&[
                ("ANTHROPIC_BASE_URL", "https://gw.example"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("CLAUDE_CODE_USE_VERTEX", "0"),
                ("CLAUDE_CODE_USE_FOUNDRY", "false"),
                ("ALL_PROXY", ""),
            ]),
            ["ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK"]
        );
        let line = gateway_warning(&["ANTHROPIC_BASE_URL", "CLAUDE_CODE_USE_BEDROCK"]);
        assert!(line.starts_with("driver launch: ANTHROPIC_BASE_URL, CLAUDE_CODE_USE_BEDROCK set"));
        assert!(line.contains("docs/DRIVER-SANDBOX.md") && !line.contains('\n'));
    }

    #[test]
    fn the_last_result_line_decides() {
        let (_d, ok) = stream(&[
            r#"{"type":"system"}"#,
            r#"{"type":"result","subtype":"error_max_turns"}"#,
            "not json",
            r#"{"type":"result","subtype":"success"}"#,
        ]);
        assert!(result_ok(&ok));
        let (_d, bad) = stream(&[
            r#"{"type":"result","subtype":"success"}"#,
            r#"{"type":"result","subtype":"error_during_execution"}"#,
        ]);
        assert!(!result_ok(&bad));
    }

    #[test]
    fn no_result_or_no_file_is_not_ok() {
        let (_d, none) = stream(&[r#"{"type":"assistant"}"#]);
        assert!(!result_ok(&none));
        assert!(!result_ok(Path::new("/nonexistent/launch-9.jsonl")));
    }

    #[test]
    fn an_oversized_line_is_skipped_not_allocated() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("big.jsonl");
        let mut body = String::from(r#"{"type":"result","subtype":"success"}"#);
        body.push('\n');
        body.push_str(&format!(
            "{{\"type\":\"assistant\",\"x\":\"{}\"}}\n",
            "a".repeat(MAX_STREAM_LINE as usize + 10)
        ));
        fs::write(&path, body).unwrap();
        assert!(
            result_ok(&path),
            "the line after the giant one is still seen"
        );
    }

    fn options() -> LaunchOptions {
        LaunchOptions {
            project: PathBuf::from("/work/proj"),
            alias: "p".to_owned(),
            run_id: "r28".to_owned(),
            prompt_file: Some(PathBuf::from("/work/prompt.md")),
            model: "haiku".to_owned(),
            loop_mode: LoopMode::FreshPerItem,
            max_budget_usd: 1.5,
            limits: CapLimits {
                dispatches: Some(3),
                wall_clock_min: Some(12.5),
                gap_rounds: Some(0),
            },
            unsandboxed: false,
            open_pr: false,
            pr_policy: crate::launcher::push::policy_for(None),
            egress_allow: Vec::new(),
        }
    }

    #[test]
    fn the_inference_total_adds_this_launchs_count_to_the_stored_one() {
        let mut state = RunState::default();
        assert_eq!(next_inference_total(&state, 0), 0, "absent counts as zero");
        assert_eq!(next_inference_total(&state, 4), 4);
        state
            .extra
            .insert(EXTRA_INFERENCE_REQUESTS.to_owned(), serde_json::json!(5));
        assert_eq!(next_inference_total(&state, 3), 8, "the sum carries on");
        state.extra.insert(
            EXTRA_INFERENCE_REQUESTS.to_owned(),
            serde_json::json!("junk"),
        );
        assert_eq!(
            next_inference_total(&state, 2),
            2,
            "a malformed total restarts"
        );
        state.extra.insert(
            EXTRA_INFERENCE_REQUESTS.to_owned(),
            serde_json::json!(u64::MAX),
        );
        assert_eq!(next_inference_total(&state, 9), u64::MAX, "saturates");
    }

    fn words(argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn launch_argv_carries_every_flag_and_the_daemon_markers() {
        let argv = words(&launch_argv(&options(), None));
        assert_eq!(
            argv,
            [
                "driver",
                "launch",
                "/work/proj",
                "r28",
                "--prompt-file",
                "/work/prompt.md",
                "--model",
                "haiku",
                "--loop-mode",
                "fresh-per-item",
                "--max-budget-usd",
                "1.5",
                "--cap-dispatches",
                "3",
                "--cap-minutes",
                "12.5",
                "--cap-gap-rounds",
                "0",
                "--foreground",
                "--daemon-child",
            ]
        );
    }

    #[test]
    fn launch_argv_leaves_the_prompt_file_off_when_none_was_given() {
        let mut opts = options();
        opts.prompt_file = None;
        let argv = words(&launch_argv(&opts, None));
        assert!(!argv.iter().any(|a| a == "--prompt-file"), "{argv:?}");
        assert_eq!(&argv[..4], ["driver", "launch", "/work/proj", "r28"]);
        assert_eq!(argv[4], "--model", "{argv:?}");
    }

    #[test]
    fn launch_argv_without_a_prompt_file_round_trips_through_the_real_parser() {
        use crate::cli::{Cli, Commands, DriverAction};
        use clap::Parser;

        let mut opts = options();
        opts.prompt_file = None;
        let mut argv = vec![OsString::from("gsd-meta-manager")];
        argv.extend(launch_argv(&opts, None));
        let cli = Cli::try_parse_from(argv).expect("the daemon's own command line parses");
        let Some(Commands::Driver {
            action: DriverAction::Launch(args),
        }) = cli.command
        else {
            panic!("not a driver launch");
        };
        assert_eq!(args.prompt_file, None);
        assert!(args.foreground && args.daemon_child);
    }

    #[test]
    fn launch_argv_puts_the_config_first_and_omits_unset_caps() {
        let mut opts = options();
        opts.limits = CapLimits::default();
        let argv = words(&launch_argv(&opts, Some(Path::new("/etc/gmm.json"))));
        assert_eq!(&argv[..3], ["--config", "/etc/gmm.json", "driver"]);
        assert!(!argv.iter().any(|a| a.starts_with("--cap-")), "{argv:?}");
        assert_eq!(&argv[argv.len() - 2..], ["--foreground", "--daemon-child"]);
    }

    #[test]
    fn launch_argv_round_trips_through_the_real_parser() {
        use crate::cli::{Cli, Commands, DriverAction, DriverLoopMode};
        use clap::Parser;

        let mut argv = vec![OsString::from("gsd-meta-manager")];
        argv.extend(launch_argv(&options(), Some(Path::new("/etc/gmm.json"))));
        let cli = Cli::try_parse_from(argv).expect("the daemon's own command line parses");
        let Some(Commands::Driver {
            action: DriverAction::Launch(args),
        }) = cli.command
        else {
            panic!("not a driver launch");
        };
        assert_eq!(args.project, "/work/proj");
        assert_eq!(args.run_id, "r28");
        assert_eq!(args.prompt_file, Some(PathBuf::from("/work/prompt.md")));
        assert_eq!(args.loop_mode, DriverLoopMode::FreshPerItem);
        assert_eq!(args.cap_dispatches, 3);
        assert_eq!(args.cap_minutes, 12.5);
        assert_eq!(args.cap_gap_rounds, 0);
        assert!(args.foreground && args.daemon_child);
    }

    #[test]
    fn budget_and_cap_flags_refuse_non_finite_zero_and_negative_values() {
        use crate::cli::Cli;
        use clap::Parser;

        let parse = |flag: &str, value: &str| {
            Cli::try_parse_from([
                "gsd-meta-manager",
                "driver",
                "launch",
                "p",
                "r1",
                "--prompt-file",
                "t.md",
                &format!("{flag}={value}"),
            ])
        };
        for flag in ["--max-budget-usd", "--cap-minutes"] {
            for bad in ["inf", "NaN", "-1", "0", "1e300", "abc"] {
                assert!(parse(flag, bad).is_err(), "{flag}={bad} must be refused");
            }
            assert!(parse(flag, "2.5").is_ok(), "{flag}=2.5");
        }
        let mut opts = options();
        opts.max_budget_usd = f64::NAN;
        assert!(check_limits(&opts).is_err());
        let mut opts = options();
        opts.limits.wall_clock_min = Some(f64::INFINITY);
        assert!(check_limits(&opts).is_err());
        assert!(check_limits(&options()).is_ok());
    }

    #[test]
    fn launch_argv_carries_unsandboxed_only_when_asked_and_it_parses_back() {
        use crate::cli::{Cli, Commands, DriverAction};
        use clap::Parser;

        assert!(!words(&launch_argv(&options(), None)).contains(&"--unsandboxed".to_owned()));
        let mut opts = options();
        opts.unsandboxed = true;
        let argv = words(&launch_argv(&opts, None));
        assert_eq!(
            &argv[argv.len() - 3..],
            ["--unsandboxed", "--foreground", "--daemon-child"]
        );

        let mut full = vec![OsString::from("gsd-meta-manager")];
        full.extend(launch_argv(&opts, None));
        let cli = Cli::try_parse_from(full).expect("the daemon's own command line parses");
        let Some(Commands::Driver {
            action: DriverAction::Launch(args),
        }) = cli.command
        else {
            panic!("not a driver launch");
        };
        assert!(args.unsandboxed);
    }

    fn limits(wall: Option<f64>, gap: Option<u32>) -> CapLimits {
        CapLimits {
            dispatches: None,
            wall_clock_min: wall,
            gap_rounds: gap,
        }
    }

    #[test]
    fn the_wall_clock_trips_one_second_past_the_limit_and_not_at_it() {
        let lim = limits(Some(10.0), None);
        assert_eq!(decide_trip(&lim, 599.0, 0), None);
        assert_eq!(decide_trip(&lim, 600.0, 0), None, "exactly the limit");
        assert_eq!(
            decide_trip(&lim, 601.0, 0),
            Some(("wall_clock_min", "10".to_owned(), "10".to_owned()))
        );
        assert!(decide_trip(&lim, 600.000_000_1, 0).is_some(), "unrounded");
    }

    #[test]
    fn the_wall_clock_compares_unrounded_seconds_and_displays_rounded_minutes() {
        // 0.05 min = 3 s. 3.0 s displays as 0.1 (half away from zero) yet does not trip.
        let lim = limits(Some(0.05), None);
        assert_eq!(display_minutes(3.0), 0.1);
        assert_eq!(decide_trip(&lim, 3.0, 0), None);
        assert_eq!(
            decide_trip(&lim, 4.2, 0),
            Some(("wall_clock_min", "0.1".to_owned(), "0.05".to_owned()))
        );
        assert_eq!(display_minutes(2.9), 0.0);
        assert_eq!(display_minutes(0.0), 0.0);
        assert_eq!(display_minutes(754.0), 12.6);
    }

    #[test]
    fn the_gap_cap_kills_at_limit_plus_two_and_not_before() {
        let lim = limits(None, Some(2));
        assert_eq!(decide_trip(&lim, 0.0, 3), None, "L + 1 is only a deny");
        assert_eq!(
            decide_trip(&lim, 0.0, 4),
            Some(("gap_rounds", "4".to_owned(), "2".to_owned()))
        );
        // Limit 0: the deny is at count 1, the kill at count 2.
        let zero = limits(None, Some(0));
        assert_eq!(decide_trip(&zero, 0.0, 1), None);
        assert!(decide_trip(&zero, 0.0, 2).is_some());
        // No limit never trips; the largest limit does not overflow.
        assert_eq!(decide_trip(&limits(None, None), 1e9, 1_000), None);
        assert_eq!(
            decide_trip(&limits(None, Some(u32::MAX)), 0.0, u32::MAX),
            Some(("gap_rounds", u32::MAX.to_string(), u32::MAX.to_string()))
        );
    }

    #[test]
    fn two_caps_crossing_on_one_tick_trip_exactly_one_and_the_wall_clock_wins() {
        let lim = limits(Some(1.0), Some(0));
        let tripped = decide_trip(&lim, 120.0, 9).expect("both are crossed");
        assert_eq!(tripped.0, "wall_clock_min");
        let marker = new_tripped();
        assert!(trip(&marker, tripped.0));
        assert!(!trip(&marker, "gap_rounds"), "a cap trips at most once");
        assert_eq!(tripped_cap(&marker).as_deref(), Some("wall_clock_min"));
    }

    #[test]
    fn runtime_max_sec_rounds_the_remaining_seconds_up_and_adds_the_grace() {
        assert_eq!(runtime_max_sec(3.0), 303);
        assert_eq!(runtime_max_sec(3.000_000_1), 304);
        assert_eq!(runtime_max_sec(0.4), 301);
        assert_eq!(runtime_max_sec(3600.0), 3900);
        assert_eq!(runtime_max_sec(f64::INFINITY), u64::MAX);
    }

    #[test]
    fn remaining_wall_clock_is_the_limit_less_the_active_seconds() {
        assert_eq!(wall_clock_remaining(None, 99.0), None);
        assert_eq!(wall_clock_remaining(Some(10.0), 0.0), Some(600.0));
        assert_eq!(wall_clock_remaining(Some(10.0), 590.5), Some(9.5));
        assert!(!exhausted(None));
        assert!(!exhausted(Some(0.001)));
        assert!(exhausted(Some(0.0)), "nothing left");
        assert!(exhausted(Some(-1.0)));
        assert!(exhausted(Some(f64::NAN)), "a NaN limit refuses");
        assert!(exhausted(wall_clock_remaining(Some(0.0), 0.0)), "limit 0");
        assert!(exhausted(wall_clock_remaining(Some(f64::NAN), 0.0)));
    }

    #[test]
    fn active_seconds_reads_the_launcher_key_and_ignores_garbage() {
        let mut state = RunState::default();
        assert_eq!(active_seconds(&state), 0.0);
        state
            .extra
            .insert(EXTRA_ACTIVE_SECONDS.to_owned(), serde_json::json!(12.5));
        assert_eq!(active_seconds(&state), 12.5);
        state
            .extra
            .insert(EXTRA_ACTIVE_SECONDS.to_owned(), serde_json::json!("many"));
        assert_eq!(active_seconds(&state), 0.0);
        state
            .extra
            .insert(EXTRA_ACTIVE_SECONDS.to_owned(), serde_json::json!(-4.0));
        assert_eq!(active_seconds(&state), 0.0);
    }

    #[test]
    fn the_worst_gap_count_is_the_maximum_over_phases() {
        let mut state = RunState::default();
        assert_eq!(worst_gap_count(&state), 0);
        state.caps.gap_rounds.per_phase.insert("1".to_owned(), 2);
        state.caps.gap_rounds.per_phase.insert("2".to_owned(), 5);
        state.caps.gap_rounds.per_phase.insert("3".to_owned(), 1);
        assert_eq!(worst_gap_count(&state), 5);
    }

    #[test]
    fn loop_modes_render_the_prompt_words() {
        assert_eq!(LoopMode::Loop.as_str(), "loop");
        assert_eq!(LoopMode::FreshPerItem.as_str(), "fresh-per-item");
    }
}
