//! `RunStore`: the one writer of a driver run's `state.json`, `LOG.md` and `DIRECTION.md`
//! frontmatter. A request is validated, then applied to a clone that is committed only after the
//! files are written.
//! Synchronous (`flock`, file I/O): never call it from an `async fn`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tempfile::NamedTempFile;

use super::counters::{observe_gap, worst_phase, GapKind, GapRoundsState};
use super::log;
use super::protocol::{self, HookPayload, Invalid, LogArgs, Request, Response, ValidatedEvent};
use super::scan::{scan_verifications, VerificationWrite};
use crate::driver::direction::{
    control_hold, parse_direction, splice_frontmatter, split_frontmatter, DirectionInfo,
    SpliceOutcome, DIRECTION_FILE,
};
use crate::driver::lock::{LockHolder, RunLock};
use crate::state_reader::driver_frontmatter::{
    read_run_file_capped, Cap, Caps, Connection, DispatchAudit, DriverFrontmatter, GapCap,
    ItemCounts, ItemState, ItemStateEntry, ItemStates, LastEvent, RunStatus, WallClockCap,
    DRIVER_FRONTMATTER_VERSION, HEARTBEAT_STALE_AFTER_S,
};
use crate::text::render_for_terminal;

pub const STATE_FILE: &str = "state.json";

pub const LOG_FILE: &str = "LOG.md";

/// Heartbeat-only events regenerate `DIRECTION.md` at most this often.
pub const HEARTBEAT_REGEN_MIN_S: i64 = 120;

/// Time budget of the `git rev-parse` behind a `dispatched` event.
pub const DISPATCH_GIT_BUDGET: Duration = Duration::from_secs(2);

const CRASH_EVIDENCE: &str = "status=running and no RUN end; lock was free";

fn schema_default() -> u32 {
    1
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Current {
    pub item: Option<String>,
    pub phase: Option<String>,
    pub step: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemRecord {
    pub state: ItemState,
    pub outcome: Option<String>,
    pub dispatches: u32,
    pub first_dispatch_at: Option<String>,
    /// The `FINDINGS: N` counts the driver's reports carried, in order.
    pub findings: Vec<i64>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ItemRecord {
    fn default() -> Self {
        ItemRecord {
            state: ItemState::Pending,
            outcome: None,
            dispatches: 0,
            first_dispatch_at: None,
            findings: Vec::new(),
            extra: Map::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StateCaps {
    pub dispatches: Cap,
    pub wall_clock_min: WallClockCap,
    pub gap_rounds: GapRoundsState,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The run's durable state. Every field defaults and unknown keys are carried in `extra`, so a
/// rewrite keeps them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunState {
    #[serde(default = "schema_default")]
    pub schema: u32,
    pub run_id: String,
    pub project_root: String,
    pub status: RunStatus,
    pub status_reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub launches: u32,
    pub current: Current,
    pub items: BTreeMap<String, ItemRecord>,
    pub connections: Vec<Connection>,
    pub caps: StateCaps,
    /// Driver-level dispatches a hook observed and the Gate allowed; the driver's own `dispatched`
    /// lines do not count.
    pub hook_dispatches: u32,
    pub denied_dispatches: u32,
    pub last_event: Option<LastEvent>,
    /// Whether the driver itself logged `RUN end` in the current launch.
    pub ended_by_driver: bool,
    /// Sorted ids that were `running` when this launch began: each needs one `recovered` before any
    /// `dispatched` is accepted.
    pub awaiting_recovery: Vec<String>,
    /// Ids whose `recovered` was accepted in this launch; a second one is refused.
    pub recovered_this_launch: Vec<String>,
    /// Unknown keys (the launcher's `auth`, `cost`, ...), kept across a rewrite.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for RunState {
    fn default() -> Self {
        RunState {
            schema: 1,
            run_id: String::new(),
            project_root: String::new(),
            status: RunStatus::Starting,
            status_reason: None,
            created_at: String::new(),
            updated_at: String::new(),
            launches: 0,
            current: Current::default(),
            items: BTreeMap::new(),
            connections: Vec::new(),
            caps: StateCaps::default(),
            hook_dispatches: 0,
            denied_dispatches: 0,
            last_event: None,
            ended_by_driver: false,
            awaiting_recovery: Vec::new(),
            recovered_this_launch: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl RunState {
    /// A fresh run: status `starting`, no launches, empty maps.
    pub fn new(run_id: &str, project_root: &str, now: &str) -> Self {
        RunState {
            run_id: run_id.to_owned(),
            project_root: project_root.to_owned(),
            created_at: now.to_owned(),
            updated_at: now.to_owned(),
            ..RunState::default()
        }
    }
}

/// The caps a launcher applies at a launch (`None` = no limit).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CapLimits {
    pub dispatches: Option<u32>,
    pub wall_clock_min: Option<f64>,
    pub gap_rounds: Option<u32>,
}

/// Launch posture keys, kept in `extra` so a build that does not know them round-trips them.
const EXTRA_SANDBOX: &str = "sandbox";
const EXTRA_SANDBOX_MISSING: &str = "sandbox_missing";
/// This launch's master-prompt version, set or removed by every [`RunStore::begin_launch`].
const EXTRA_PROMPT_VERSION: &str = "prompt_version";

/// Posture keys in `extra`. The first three are per launch: [`RunStore::begin_launch`] clears them,
/// [`RunStore::record_launch_posture`] sets them. None may collide with [`RUN_STATE_FIELDS`].
const EXTRA_PROTECTIONS_ABSENT: &str = "protections_absent";
const EXTRA_EGRESS_ALLOW: &str = "egress_allow";
const EXTRA_AUTH: &str = "auth";
/// What the launcher found in the checkout compared with its state before the first launch;
/// run-cumulative, so `begin_launch` leaves it.
pub const EXTRA_PLANTED: &str = "planted";
/// Inference requests the run's proxy forwarded, run-cumulative.
pub const EXTRA_INFERENCE_REQUESTS: &str = "inference_requests";

pub const EXTRA_ACTIVE_SECONDS: &str = "active_seconds";

/// Serialized [`RunState`] field names, which [`RunStore::set_launcher_key`] refuses.
const RUN_STATE_FIELDS: [&str; 18] = [
    "schema",
    "run_id",
    "project_root",
    "status",
    "status_reason",
    "created_at",
    "updated_at",
    "launches",
    "current",
    "items",
    "connections",
    "caps",
    "hook_dispatches",
    "denied_dispatches",
    "last_event",
    "ended_by_driver",
    "awaiting_recovery",
    "recovered_this_launch",
];

pub const EXTRA_PUSH: &str = "push";

const CAP_REASON_PREFIX: &str = "launcher-cap:";

pub const PUSH_REFUSED_PREFIX: &str = "push-refused:";

/// `{status, status_reason}` from before a push refusal parked the run; only the store writes it.
const EXTRA_BEFORE_PUSH_PARK: &str = "status_before_push_refusal";

/// What the launcher's push step records about a push (`state.json` `push`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRecord {
    /// RFC3339 UTC at second precision.
    pub at: String,
    /// The destination ref, `refs/heads/gsd-auto/<alias>/<run-id>`.
    pub dest: String,
    /// The full sha of the tip that was sent.
    pub sha: String,
    /// `pushed`.
    pub outcome: String,
    pub pr: Option<String>,
    /// What the credential scans left unread, by count; `None` when they read
    /// everything.
    pub not_scanned: Option<String>,
}

/// The posture a launch records after [`RunStore::begin_launch`]. `None` leaves a key absent (not
/// recorded); `Some(vec![])` records an empty list (lacked nothing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchPosture {
    /// The protections this launch lacks, in the fixed vocabulary order.
    pub protections_absent: Option<Vec<String>>,
    /// The hosts the CONNECT proxy may reach for this launch.
    pub egress_allow: Option<Vec<String>>,
    /// `setup-token` | `host-token`.
    pub auth: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverSpec {
    pub model: Option<String>,
    pub mode: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaunchSpec {
    /// How the launcher runs the driver (`standalone`, `bwrap`, ...); the launcher
    /// connection's `mode` and the `mode=` of the `RUN | launch` line.
    pub launcher_mode: String,
    pub limits: CapLimits,
    pub driver: Option<DriverSpec>,
    pub scope_unit: Option<String>,
    /// `bwrap-scope` `degraded`; `None` for a launch that is not the sandbox launcher's (`driverctl
    /// serve`).
    pub sandbox: Option<String>,
    /// What the host probes found missing, for a degraded launch.
    pub sandbox_missing: Vec<String>,
    /// `driver-prompt/1.0.0` or `custom:<sha8>`; `None` for a launch that is not the launcher's
    /// (`driverctl serve`).
    pub prompt_version: Option<String>,
}

/// What the Gate decided about a driver-level dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    /// Refuse the dispatch; the reason goes back to the hook and into the LOG.
    Deny(String),
}

/// Decides a driver-level dispatch. The third argument is `DIRECTION.md`'s current `control` word,
/// so a human `pause`/`stop` reaches the gate without it reading files.
pub type Gate = Box<dyn FnMut(&HookPayload, &RunState, Option<&str>) -> GateDecision + Send>;

/// The store's time source, replaceable for tests.
pub type Clock = Box<dyn Fn() -> DateTime<Utc> + Send>;

/// A terminal status only the launcher may record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalStatus {
    Crashed,
    Stalled,
    Stopped,
    /// Parked without relaunching: quota exhausted or token rejected.
    Parked,
}

impl TerminalStatus {
    fn run_status(self) -> RunStatus {
        match self {
            TerminalStatus::Crashed => RunStatus::Crashed,
            TerminalStatus::Stalled => RunStatus::Stalled,
            TerminalStatus::Stopped => RunStatus::Stopped,
            TerminalStatus::Parked => RunStatus::Parked,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalOutcome {
    Applied,
    /// A driver `RUN end` is on record; the status stays as the driver set it.
    KeptDriverEnd,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    Io {
        detail: String,
    },
    /// `state.json` exists but does not parse: the store refuses to open rather than overwrite what
    /// it cannot read.
    CorruptState {
        detail: String,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io { detail } => write!(f, "run store I/O failed: {detail}"),
            StoreError::CorruptState { detail } => {
                write!(
                    f,
                    "state.json is corrupt, refusing to overwrite it: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for StoreError {}

fn io_err(context: &str) -> impl Fn(std::io::Error) -> StoreError + '_ {
    move |e| StoreError::Io {
        detail: format!("{context}: {e}"),
    }
}

struct LogEntry {
    item: String,
    event: &'static str,
    kv: Vec<(&'static str, Option<String>)>,
    detail: Vec<String>,
}

impl LogEntry {
    fn run(event: &'static str, kv: Vec<(&'static str, Option<String>)>) -> Self {
        LogEntry {
            item: "RUN".to_owned(),
            event,
            kv,
            detail: Vec::new(),
        }
    }
}

/// One line, no `|`, at most 200 characters. Launcher text is trusted, so it is cleaned, not
/// refused.
fn header_safe(value: &str) -> String {
    let cleaned: String = value
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '|') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .take(200)
        .collect();
    cleaned.trim().to_owned()
}

/// The reason as is when valid, else cleaned with [`header_safe`]; never empty.
fn clean_reason(reason: &str) -> String {
    log::one_line("reason", Some(reason), 200).unwrap_or_else(|_| {
        let cleaned = header_safe(reason);
        if cleaned.is_empty() {
            "unspecified".to_owned()
        } else {
            cleaned
        }
    })
}

/// A non-array value counts as absent; non-string items are skipped.
fn extra_string_list(state: &RunState, key: &str) -> Option<Vec<String>> {
    state.extra.get(key).and_then(Value::as_array).map(|items| {
        items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    })
}

/// The latest connected driver connection.
fn driver_connection(state: &mut RunState) -> Option<&mut Connection> {
    state
        .connections
        .iter_mut()
        .rev()
        .find(|c| c.role == "driver" && c.state == "connected")
}

/// The nodename from `uname(2)`, not a `/proc` file, which macOS lacks. Non-UTF-8 or empty gives
/// `None`.
fn host_name() -> Option<String> {
    rustix::system::uname()
        .nodename()
        .to_str()
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

pub struct RunStore {
    run_dir: PathBuf,
    project: PathBuf,
    state: RunState,
    /// Held for the store's whole life: dropping it releases the run lock.
    lock: RunLock,
    clock: Clock,
    /// Allows everything until one is installed.
    gate: Gate,
    last_regen: Option<DateTime<Utc>>,
    /// A heartbeat rewrote `state.json` but its regeneration was coalesced away.
    heartbeat_pending: bool,
    /// The last splice's outcome or error text, so a tool-health line is written once per
    /// transition.
    last_splice: Option<Result<SpliceOutcome, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Regen {
    Always,
    /// Only when [`HEARTBEAT_REGEN_MIN_S`] has passed since the last regeneration, or there has
    /// been none.
    HeartbeatOnly,
}

/// Item counts and states in DIRECTION order, caps with `gap_rounds` from the worst phase, the
/// dispatch audit. Pure, so `driver new` shares it before any store exists.
pub fn frontmatter_for(state: &RunState, direction: &DirectionInfo) -> DriverFrontmatter {
    let mut ids: Vec<String> = Vec::new();
    let source: Vec<&String> = if direction.items.is_empty() {
        state.items.keys().collect()
    } else {
        direction.items.iter().map(|i| &i.id).collect()
    };
    for id in source {
        // A duplicated `### I-01` header must not become a duplicate YAML key.
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }

    let mut counts = ItemCounts {
        total: u32::try_from(ids.len()).unwrap_or(u32::MAX),
        ..ItemCounts::default()
    };
    let mut entries = Vec::with_capacity(ids.len());
    for id in &ids {
        let record = state.items.get(id);
        let item_state = record.map_or(ItemState::Pending, |r| r.state);
        match item_state {
            ItemState::Pending => counts.pending += 1,
            ItemState::Running => counts.running += 1,
            ItemState::Done => counts.done += 1,
            ItemState::Parked => counts.parked += 1,
            ItemState::Failed => counts.failed += 1,
        }
        entries.push((
            id.clone(),
            ItemStateEntry {
                state: item_state,
                dispatches: record.map_or(0, |r| r.dispatches),
                outcome: record.and_then(|r| r.outcome.clone()),
            },
        ));
    }

    let (phase, used) = worst_phase(&state.caps.gap_rounds);
    let logged = state
        .items
        .values()
        .fold(0u32, |acc, r| acc.saturating_add(r.dispatches));

    DriverFrontmatter {
        generated_by: format!("driverctl {}", env!("CARGO_PKG_VERSION")),
        driver_frontmatter_version: DRIVER_FRONTMATTER_VERSION,
        run_id: state.run_id.clone(),
        status: state.status.clone(),
        status_reason: state.status_reason.clone(),
        control: direction.control.clone(),
        current_item: state.current.item.clone(),
        current_phase: state.current.phase.clone(),
        current_step: state.current.step.clone(),
        items: counts,
        item_states: ItemStates(entries),
        caps: Caps {
            dispatches: state.caps.dispatches.clone(),
            wall_clock_min: state.caps.wall_clock_min.clone(),
            gap_rounds: GapCap {
                used,
                limit: state.caps.gap_rounds.limit,
                phase,
            },
        },
        dispatch_audit: DispatchAudit {
            logged,
            observed: state.hook_dispatches,
            denied: state.denied_dispatches,
        },
        launches: state.launches,
        sandbox: state
            .extra
            .get(EXTRA_SANDBOX)
            .and_then(Value::as_str)
            .map(str::to_owned),
        sandbox_missing: extra_string_list(state, EXTRA_SANDBOX_MISSING),
        prompt_version: state
            .extra
            .get(EXTRA_PROMPT_VERSION)
            .and_then(Value::as_str)
            .map(str::to_owned),
        auth: state
            .extra
            .get(EXTRA_AUTH)
            .and_then(Value::as_str)
            .map(str::to_owned),
        protections_absent: extra_string_list(state, EXTRA_PROTECTIONS_ABSENT),
        egress_allow: extra_string_list(state, EXTRA_EGRESS_ALLOW),
        inference_requests: state
            .extra
            .get(EXTRA_INFERENCE_REQUESTS)
            .and_then(Value::as_u64),
        planted: extra_string_list(state, EXTRA_PLANTED),
        connected: state.connections.clone(),
        heartbeat_stale_after_s: HEARTBEAT_STALE_AFTER_S,
        last_event: state.last_event.clone().unwrap_or_default(),
        updated_at: state.updated_at.clone(),
    }
}

impl RunStore {
    /// Open the store for `run_dir`, holding `lock` until it is dropped.
    pub fn open(run_dir: &Path, project: &Path, lock: RunLock) -> Result<Self, StoreError> {
        Self::open_with_clock(run_dir, project, lock, Box::new(Utc::now))
    }

    /// [`open`](Self::open) with an injected clock. An unparsable `state.json`, a symlink, a FIFO
    /// or a file over 1 MiB is [`StoreError::CorruptState`] and is never overwritten.
    pub fn open_with_clock(
        run_dir: &Path,
        project: &Path,
        lock: RunLock,
        clock: Clock,
    ) -> Result<Self, StoreError> {
        let state_path = run_dir.join(STATE_FILE);
        // Guarded read. No link-count check: the read is read-only and `write_state` renames, which
        // never writes through a link.
        let state = match read_run_file_capped(&state_path) {
            Ok(bytes) => serde_json::from_slice::<RunState>(&bytes).map_err(|e| {
                StoreError::CorruptState {
                    detail: format!("{}: {e}", state_path.display()),
                }
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let run_id = run_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                RunState::new(
                    &run_id,
                    &project.to_string_lossy(),
                    &log::utc_string(clock()),
                )
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                return Err(StoreError::CorruptState {
                    detail: format!("{}: {e}", state_path.display()),
                })
            }
            Err(e) => return Err(io_err("read state.json")(e)),
        };
        Ok(RunStore {
            run_dir: run_dir.to_owned(),
            project: project.to_owned(),
            state,
            lock,
            clock,
            gate: Box::new(|_, _, _| GateDecision::Allow),
            last_regen: None,
            heartbeat_pending: false,
            last_splice: None,
        })
    }

    /// Install the dispatch gate; the default allows every dispatch.
    pub fn set_gate(&mut self, gate: Gate) {
        self.gate = gate;
    }

    pub fn state(&self) -> &RunState {
        &self.state
    }

    pub fn holder(&self) -> &LockHolder {
        self.lock.holder()
    }

    fn now_string(&self) -> String {
        log::utc_string((self.clock)())
    }

    fn log_path(&self) -> PathBuf {
        self.run_dir.join(LOG_FILE)
    }

    /// `DIRECTION.md`'s control word and items. `NotFound` means no direction (a bare `driverctl
    /// serve`); any other read error is `Err`: the control word is unknown, which dispatch treats
    /// as a hold.
    fn direction_read(&self) -> Result<DirectionInfo, String> {
        // A planted FIFO, symlink or oversized file is an `Err` (the gate then denies), never a
        // blocked or unbounded read.
        let bytes = match read_run_file_capped(&self.run_dir.join(DIRECTION_FILE)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(DirectionInfo::default())
            }
            Err(e) => return Err(e.kind().to_string()),
        };
        let text = String::from_utf8_lossy(&bytes);
        let (_, body) = split_frontmatter(&text);
        Ok(parse_direction(body))
    }

    /// As [`Self::direction_read`], but an unreadable file reads as empty.
    fn direction_info(&self) -> DirectionInfo {
        self.direction_read().unwrap_or_default()
    }

    /// `state.json` via a temp file in the run dir: write, mode 0644, fsync, rename.
    fn write_state(&self, state: &RunState) -> Result<(), StoreError> {
        let mut json = serde_json::to_string_pretty(state).map_err(|e| StoreError::Io {
            detail: format!("serialize state.json: {e}"),
        })?;
        json.push('\n');
        let mut tmp = NamedTempFile::new_in(&self.run_dir).map_err(io_err("create state temp"))?;
        tmp.write_all(json.as_bytes())
            .map_err(io_err("write state temp"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o644))
                .map_err(io_err("chmod state temp"))?;
        }
        tmp.as_file()
            .sync_all()
            .map_err(io_err("fsync state temp"))?;
        tmp.persist(self.run_dir.join(STATE_FILE))
            .map_err(|e| io_err("persist state.json")(e.error))?;
        Ok(())
    }

    /// `state.json` is saved first, so a failed save leaves no LOG event the counters never saw; if
    /// the LOG append then fails, the old `state.json` is written back.
    fn commit(
        &mut self,
        mut next: RunState,
        entries: &[LogEntry],
        regen: Regen,
    ) -> Result<(), StoreError> {
        let now = self.now_string();
        let mut data = String::new();
        if let Some(last) = entries.last() {
            for e in entries {
                data.push_str(&log::format_line(&now, &e.item, e.event, &e.kv, &e.detail));
            }
            next.last_event = Some(LastEvent {
                at: Some(now.clone()),
                item: Some(last.item.clone()),
                event: Some(last.event.to_owned()),
                summary: Some(log::summary(&last.kv)),
            });
        }
        next.updated_at = now;
        self.write_state(&next)?;
        if !data.is_empty() {
            if let Err(e) = log::append(&self.log_path(), &data) {
                if let Err(undo) = self.write_state(&self.state) {
                    eprintln!(
                        "driverctl: could not restore state.json after a failed LOG append: {undo}"
                    );
                }
                return Err(io_err("append LOG.md")(e));
            }
        }
        self.state = next;
        match regen {
            Regen::Always => {
                self.regen();
                self.heartbeat_pending = false;
            }
            Regen::HeartbeatOnly => {
                if self.regen_due() {
                    self.regen();
                    self.heartbeat_pending = false;
                } else {
                    self.heartbeat_pending = true;
                }
            }
        }
        Ok(())
    }

    /// `>=`: exactly 120 s regenerates.
    fn regen_due(&self) -> bool {
        let now = (self.clock)();
        self.last_regen
            .is_none_or(|last| (now - last).num_milliseconds() >= HEARTBEAT_REGEN_MIN_S * 1000)
    }

    /// Regenerate a suppressed heartbeat once it is due, so the frontmatter does not look stale
    /// while the real heartbeat is fresh. Returns whether it did.
    pub fn flush_heartbeat(&mut self) -> bool {
        if !self.heartbeat_pending || !self.regen_due() {
            return false;
        }
        self.regen();
        self.heartbeat_pending = false;
        true
    }

    pub fn frontmatter(&self) -> DriverFrontmatter {
        frontmatter_for(&self.state, &self.direction_info())
    }

    /// The text of the frontmatter block, as `show` replies with it.
    pub fn frontmatter_text(&self) -> String {
        self.frontmatter().emit()
    }

    /// A run dir without `DIRECTION.md` has nothing to regenerate.
    fn regen(&mut self) {
        if !self.run_dir.join(DIRECTION_FILE).exists() {
            return;
        }
        let text = self.frontmatter_text();
        // A lost race or splice error does not fail the request: the event is already durable. It
        // is logged as a tool-health line.
        let report = splice_frontmatter(&self.run_dir, &text);
        self.last_regen = Some((self.clock)());

        // The log gives the error text: it may be the only place naming a human save that could not
        // be put back. Escaped to stay one line.
        let (result, lock_timed_out) = match report {
            Ok(r) => (Ok(r.outcome), r.lock_timed_out),
            Err(e) => (Err(render_for_terminal(&e.to_string()).to_string()), false),
        };
        let mut health = Vec::new();
        if lock_timed_out {
            health.push(LogEntry::run("direction-lock-timeout", Vec::new()));
        }
        // Once per transition, so a heartbeat flood against a half-saved body cannot spam LOG.md.
        if self.last_splice.as_ref() != Some(&result) {
            match &result {
                Ok(SpliceOutcome::SkippedInsaneBody) => {
                    health.push(LogEntry::run("skipped-insane-body", Vec::new()));
                }
                Ok(SpliceOutcome::GaveUp) => {
                    health.push(LogEntry::run("splice-gave-up", Vec::new()));
                }
                Ok(SpliceOutcome::Ok | SpliceOutcome::NoDirection) => {}
                Err(reason) => {
                    let mut entry = LogEntry::run("splice-failed", Vec::new());
                    entry.detail.push(reason.clone());
                    health.push(entry);
                }
            }
        }
        self.last_splice = Some(result);
        if !health.is_empty() {
            let now = self.now_string();
            let data: String = health
                .iter()
                .map(|e| log::format_line(&now, &e.item, e.event, &e.kv, &e.detail))
                .collect();
            // Tool-health lines are best effort and do not update `last_event`.
            let _ = log::append(&self.log_path(), &data);
        }
    }

    /// Logs `crash-detected` if the last launch left the run `running`/`starting` without a driver
    /// `RUN end`, marks connected connections `lost`, keeps the last four non-launcher ones, then
    /// records the new launch.
    pub fn begin_launch(&mut self, spec: LaunchSpec) -> Result<(), StoreError> {
        let now = self.now_string();
        let mut next = self.state.clone();
        let mut entries = Vec::new();

        if matches!(next.status, RunStatus::Running | RunStatus::Starting)
            && next.launches > 0
            && !next.ended_by_driver
        {
            entries.push(LogEntry::run(
                "crash-detected",
                vec![
                    ("previous_launch", Some(next.launches.to_string())),
                    ("evidence", Some(CRASH_EVIDENCE.to_owned())),
                ],
            ));
        }

        for c in &mut next.connections {
            if c.state == "connected" {
                c.state = "lost".to_owned();
            }
        }
        next.connections.retain(|c| c.role != "launcher");
        if next.connections.len() > 4 {
            let drop = next.connections.len() - 4;
            next.connections.drain(..drop);
        }

        next.launches = next.launches.saturating_add(1);
        next.ended_by_driver = false;
        // Each item left `running` needs one `recovered` before this launch may dispatch.
        next.awaiting_recovery = next
            .items
            .iter()
            .filter(|(_, record)| record.state == ItemState::Running)
            .map(|(id, _)| id.clone())
            .collect();
        next.recovered_this_launch.clear();
        next.status = RunStatus::Running;
        next.status_reason = None;
        next.extra.remove(EXTRA_BEFORE_PUSH_PARK);
        next.caps.dispatches.limit = spec.limits.dispatches;
        next.caps.wall_clock_min.limit = spec.limits.wall_clock_min;
        next.caps.gap_rounds.limit = spec.limits.gap_rounds;
        // The posture is per launch: an earlier launch's key must not describe this one.
        match &spec.sandbox {
            Some(sandbox) => {
                next.extra.insert(
                    EXTRA_SANDBOX.to_owned(),
                    Value::String(header_safe(sandbox)),
                );
            }
            None => {
                next.extra.remove(EXTRA_SANDBOX);
            }
        }
        if spec.sandbox_missing.is_empty() {
            next.extra.remove(EXTRA_SANDBOX_MISSING);
        } else {
            next.extra.insert(
                EXTRA_SANDBOX_MISSING.to_owned(),
                Value::Array(
                    spec.sandbox_missing
                        .iter()
                        .map(|m| Value::String(header_safe(m)))
                        .collect(),
                ),
            );
        }

        // The prompt version is per launch too.
        let prompt_version = spec.prompt_version.as_deref().map(header_safe);
        match &prompt_version {
            Some(version) => {
                next.extra.insert(
                    EXTRA_PROMPT_VERSION.to_owned(),
                    Value::String(version.clone()),
                );
            }
            None => {
                next.extra.remove(EXTRA_PROMPT_VERSION);
            }
        }

        // Per launch too: cleared here, then recorded again by the launcher. `planted` and
        // `inference_requests` are run-cumulative and stay.
        for key in [EXTRA_PROTECTIONS_ABSENT, EXTRA_EGRESS_ALLOW, EXTRA_AUTH] {
            next.extra.remove(key);
        }

        let host = host_name();
        let launcher_mode = header_safe(&spec.launcher_mode);
        next.connections.push(Connection {
            role: "launcher".to_owned(),
            state: "connected".to_owned(),
            session_id: None,
            model: None,
            mode: Some(launcher_mode.clone()),
            pid: Some(std::process::id()),
            scope_unit: spec.scope_unit.clone(),
            host: host.clone(),
            started_at: Some(now.clone()),
            last_heartbeat: Some(now.clone()),
        });
        let mut model = None;
        if let Some(driver) = &spec.driver {
            model = driver.model.as_deref().map(header_safe);
            next.connections.push(Connection {
                role: "driver".to_owned(),
                state: "connected".to_owned(),
                session_id: None,
                model: driver.model.clone(),
                mode: Some(driver.mode.clone()),
                pid: None,
                scope_unit: spec.scope_unit.clone(),
                host,
                started_at: Some(now.clone()),
                last_heartbeat: None,
            });
        }
        entries.push(LogEntry::run(
            "launch",
            vec![
                ("n", Some(next.launches.to_string())),
                ("mode", Some(launcher_mode)),
                ("model", model),
                ("prompt", prompt_version),
            ],
        ));
        self.commit(next, &entries, Regen::Always)
    }

    /// Never panics: every failure is a [`Response`].
    pub fn handle(&mut self, request: Request) -> Response {
        match request {
            Request::Show => Response::frontmatter(self.frontmatter_text()),
            Request::Log { event, args } => self.handle_log(&event, &args),
            Request::Hook { payload } => self.handle_hook(&payload),
        }
    }

    pub fn handle_json(&mut self, bytes: &[u8]) -> Response {
        match protocol::parse_request(bytes) {
            Ok(request) => self.handle(request),
            Err(Invalid(message)) => Response::rejected(message),
        }
    }

    /// The first item still needing its `recovered`. An id the human removed from `DIRECTION.md`
    /// cannot be recovered (only listed items are accepted), so it does not block.
    fn blocking_recovery(&self, direction: &DirectionInfo) -> Option<&String> {
        self.state
            .awaiting_recovery
            .iter()
            .find(|id| direction.items.is_empty() || direction.items.iter().any(|i| &i.id == *id))
    }

    /// Why `event` is refused: a human `pause`/`stop`, items left unrecovered by a crash, or a
    /// second `recovered` of one item in a launch.
    fn recovery_rejection(
        &self,
        event: &ValidatedEvent,
        direction: &DirectionInfo,
    ) -> Option<String> {
        match event {
            ValidatedEvent::Dispatched { .. } => {
                // A human `pause`/`stop` also stops the driver's own `dispatched` record; checked
                // first so a paused relaunch names the control word.
                if let Some(word) = direction.control.as_deref().and_then(control_hold) {
                    return Some(format!(
                        "control={word}: dispatch nothing new; record the in-flight report, \
                         then end --reason {word}"
                    ));
                }
                let blocking = self.blocking_recovery(direction)?;
                Some(format!(
                    "reconcile first: {blocking} was running at launch start; record driverctl \
                     log recovered --item {blocking} --action {}",
                    protocol::RECOVER_ACTIONS.join("|")
                ))
            }
            ValidatedEvent::Recovered { item, .. }
                if self.state.recovered_this_launch.contains(item) =>
            {
                Some(format!("already recovered in this launch: {item}"))
            }
            _ => None,
        }
    }

    /// An `end` after a cap stopped the launch is only logged: applying it would show a stopped run
    /// as running or done.
    fn handle_log(&mut self, event: &str, args: &LogArgs) -> Response {
        let read = self.direction_read();
        // Fail closed: with `DIRECTION.md` unreadable a pause/stop is unknown, so `dispatched` is
        // refused.
        if event == "dispatched" {
            if let Err(kind) = &read {
                return Response::rejected(format!(
                    "DIRECTION.md is unreadable ({kind}): control unknown, dispatch nothing new"
                ));
            }
        }
        let direction = read.unwrap_or_default();
        let ids: Vec<String> = direction.items.iter().map(|i| i.id.clone()).collect();
        let validated = match protocol::validate_log(event, args, &ids) {
            Ok(v) => v,
            Err(Invalid(message)) => return Response::rejected(message),
        };

        let (budget, base) = match &validated {
            ValidatedEvent::Dispatched { item, .. } => (
                direction
                    .items
                    .iter()
                    .find(|i| &i.id == item)
                    .and_then(|i| i.budget.get("dispatches").copied()),
                self.git_base(),
            ),
            _ => (None, None),
        };

        if let Some(message) = self.recovery_rejection(&validated, &direction) {
            return Response::rejected(message);
        }

        let now = self.now_string();
        let mut next = self.state.clone();
        if let ValidatedEvent::Recovered { item, .. } = &validated {
            // Moved in the same committed state, so a store restart keeps it.
            next.awaiting_recovery.retain(|id| id != item);
            if !next.recovered_this_launch.contains(item) {
                next.recovered_this_launch.push(item.clone());
            }
        }
        let end_is_late =
            matches!(validated, ValidatedEvent::End { .. }) && stopped_by_cap(&self.state);
        let entry = apply_event(&mut next, validated, &now, budget, base);
        if end_is_late {
            next.status = self.state.status.clone();
            next.status_reason = self.state.status_reason.clone();
            next.ended_by_driver = self.state.ended_by_driver;
        }
        match self.commit(next, &[entry], Regen::Always) {
            Ok(()) => Response::ok(),
            Err(e) => Response::rejected(format!("internal: {e}")),
        }
    }

    /// A driver-level dispatch (`PreToolUse` `Agent`/`Task` without `agent_id`) goes to the Gate
    /// and is counted as allowed or denied. Session events maintain the driver connection; anything
    /// else is a heartbeat.
    fn handle_hook(&mut self, payload: &HookPayload) -> Response {
        if let Err(Invalid(message)) = protocol::validate_hook(payload) {
            return Response::rejected(message);
        }
        let now = self.now_string();
        let mut next = self.state.clone();
        let mut entries = Vec::new();
        let mut regen = Regen::HeartbeatOnly;
        let mut reply = Response::ok();

        let has_driver = driver_connection(&mut next).is_some_and(|c| {
            c.last_heartbeat = Some(now.clone());
            true
        });
        let session = payload
            .session_id
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_owned());
        let optional = |v: &Option<String>| {
            v.as_ref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_owned())
        };

        match payload.hook_event_name.as_deref() {
            Some("SessionStart") if has_driver => {
                if let Some(c) = driver_connection(&mut next) {
                    c.session_id = payload.session_id.clone();
                }
                entries.push(LogEntry::run(
                    "connect",
                    vec![("session", session), ("source", optional(&payload.source))],
                ));
                regen = Regen::Always;
            }
            Some("SessionEnd") => {
                if let Some(c) = driver_connection(&mut next) {
                    c.state = "disconnected".to_owned();
                }
                entries.push(LogEntry::run(
                    "disconnect",
                    vec![("session", session), ("reason", optional(&payload.reason))],
                ));
                regen = Regen::Always;
            }
            _ if payload.is_gate() => {
                let decision = match self.direction_read() {
                    Ok(direction) => {
                        match (self.gate)(payload, &self.state, direction.control.as_deref()) {
                            // Refuses the Agent call itself, not only the `dispatched` record,
                            // while a crashed item is unrecovered. The gate's denials come first.
                            GateDecision::Allow => match self.blocking_recovery(&direction) {
                                Some(id) => GateDecision::Deny(format!(
                                    "reconcile first: {id} was running at launch start; log \
                                     recovered for it before dispatching anything new"
                                )),
                                None => GateDecision::Allow,
                            },
                            deny => deny,
                        }
                    }
                    // Fail closed: an unreadable `DIRECTION.md` hides a pause.
                    Err(kind) => GateDecision::Deny(format!(
                        "DIRECTION.md is unreadable ({kind}): control unknown, dispatch nothing new"
                    )),
                };
                match decision {
                    GateDecision::Allow => {
                        next.hook_dispatches = next.hook_dispatches.saturating_add(1);
                        next.caps.dispatches.used = next.hook_dispatches;
                    }
                    GateDecision::Deny(reason) => {
                        next.denied_dispatches = next.denied_dispatches.saturating_add(1);
                        let logged = log::one_line("reason", Some(&reason), 200)
                            .unwrap_or_else(|_| "launcher cap".to_owned());
                        entries.push(LogEntry::run(
                            "dispatch-denied",
                            vec![("reason", Some(logged))],
                        ));
                        reply = Response::deny(reason);
                    }
                }
                regen = Regen::Always;
            }
            _ => {}
        }

        match self.commit(next, &entries, regen) {
            Ok(()) => reply,
            // A denial is enforced even if it could not be recorded.
            Err(_) if reply.deny.is_some() => reply,
            Err(e) => Response::rejected(format!("internal: {e}")),
        }
    }

    /// Feed one `gaps_found` VERIFICATION.md write to the gap-round counter. Launcher-side only: a
    /// count is never derived from anything the driver sends.
    pub fn observe_verification(
        &mut self,
        write: &VerificationWrite,
    ) -> Result<GapKind, StoreError> {
        let mut next = self.state.clone();
        let (kind, count) = observe_gap(
            &mut next.caps.gap_rounds,
            &write.phase,
            write.mtime,
            &write.digest,
            Some(&write.file),
        );
        let phase = Some(header_safe(&write.phase));
        let file = Some(header_safe(&write.file));
        let entry = match kind {
            GapKind::Duplicate => return Ok(kind),
            GapKind::New => LogEntry::run(
                "gap-observed",
                vec![
                    ("phase", phase),
                    ("count", Some(count.to_string())),
                    ("file", file),
                    ("source", Some("driverctl-scan".to_owned())),
                ],
            ),
            GapKind::Coalesced => LogEntry::run(
                "gap-coalesced",
                vec![
                    ("phase", phase),
                    ("count", Some(count.to_string())),
                    ("file", file),
                ],
            ),
        };
        self.commit(next, &[entry], Regen::Always)?;
        Ok(kind)
    }

    /// Returns how many observations changed the counter (new or coalesced).
    pub fn scan_tick(&mut self) -> Result<usize, StoreError> {
        let writes = scan_verifications(&self.project);
        self.observe_verifications(&writes)
    }

    /// Callers behind a mutex run [`scan_verifications`] on this path before locking, so file I/O
    /// never runs under the single-writer lock.
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// [`observe_verification`](Self::observe_verification) for already-scanned writes; returns how
    /// many changed the counter.
    pub fn observe_verifications(
        &mut self,
        writes: &[VerificationWrite],
    ) -> Result<usize, StoreError> {
        let mut changed = 0;
        for write in writes {
            if self.observe_verification(write)? != GapKind::Duplicate {
                changed += 1;
            }
        }
        Ok(changed)
    }

    /// Record how a launch ended. Launcher-side only: nothing on the socket reaches it, so the
    /// driver cannot forge `crashed` or `stalled`. A driver `RUN end` is kept
    /// ([`TerminalOutcome::KeptDriverEnd`]).
    pub fn set_terminal(
        &mut self,
        status: TerminalStatus,
        reason: &str,
    ) -> Result<TerminalOutcome, StoreError> {
        // Only a terminal driver end is kept: `fresh-exit` leaves `running`, which with the lock
        // released reads as `crashed`.
        if self.state.ended_by_driver && self.state.status.is_terminal() {
            return Ok(TerminalOutcome::KeptDriverEnd);
        }
        let reason = clean_reason(reason);
        let mut next = self.state.clone();
        next.status = status.run_status();
        next.status_reason = Some(reason.clone());
        for c in &mut next.connections {
            if c.state == "connected" {
                c.state = "disconnected".to_owned();
            }
        }
        let entry = LogEntry::run(
            "launch-end",
            vec![
                ("status", Some(next.status.as_str().to_owned())),
                ("reason", Some(reason)),
            ],
        );
        self.commit(next, &[entry], Regen::Always)?;
        Ok(TerminalOutcome::Applied)
    }

    /// Record a launch end without touching status, reason or `ended_by_driver`, so
    /// [`begin_launch`](Self::begin_launch)'s crash rule still reads the driver's own end.
    /// Launcher-side only.
    pub fn end_launch(&mut self, rc: Option<i32>) -> Result<(), StoreError> {
        let mut next = self.state.clone();
        for c in &mut next.connections {
            if c.state == "connected" {
                c.state = "disconnected".to_owned();
            }
        }
        let entry = LogEntry::run(
            "launch-end",
            vec![
                ("rc", rc.map(|rc| rc.to_string())),
                ("status", Some(next.status.as_str().to_owned())),
            ],
        );
        self.commit(next, &[entry], Regen::Always)
    }

    /// Record a tripped hard cap: status `stopped`, reason `launcher-cap:<cap>`, unless the driver
    /// already ended or paused the run. Launcher-side only; committed before the launcher stops the
    /// scope.
    pub fn trip_cap(&mut self, cap: &str, used: &str, limit: &str) -> Result<(), StoreError> {
        let cap = header_safe(cap);
        let mut next = self.state.clone();
        let ended =
            next.ended_by_driver && (next.status.is_terminal() || next.status == RunStatus::Paused);
        if !ended {
            next.status = RunStatus::Stopped;
            next.status_reason = Some(format!("{CAP_REASON_PREFIX}{cap}"));
        }
        let entry = LogEntry::run(
            "cap-tripped",
            vec![
                ("cap", Some(cap)),
                ("used", Some(header_safe(used))),
                ("limit", Some(header_safe(limit))),
                ("action", Some("kill-scope".to_owned())),
            ],
        );
        self.commit(next, &[entry], Regen::Always)
    }

    /// Write one launcher-owned `extra` key. A typed [`RunState`] field name is refused, so this
    /// cannot write `status`, `caps` or `launches`. Launcher-side only.
    pub fn set_launcher_key(&mut self, key: &'static str, value: Value) -> Result<(), StoreError> {
        if RUN_STATE_FIELDS.contains(&key) {
            return Err(StoreError::Io {
                detail: format!("{key:?} is a typed run-state field, not a launcher key"),
            });
        }
        let mut next = self.state.clone();
        next.extra.insert(key.to_owned(), value);
        self.commit(next, &[], Regen::HeartbeatOnly)
    }

    /// [`set_launcher_key`](Self::set_launcher_key) for a list, each item made header-safe.
    /// Launcher-side only.
    pub fn set_launcher_list(
        &mut self,
        key: &'static str,
        items: &[String],
    ) -> Result<(), StoreError> {
        let list = items
            .iter()
            .map(|item| Value::String(header_safe(item)))
            .collect();
        self.set_launcher_key(key, Value::Array(list))
    }

    /// Record this launch's posture and regenerate the frontmatter at once. `None` leaves a key
    /// absent; `Some(vec![])` stores an empty array. Launcher-side only.
    pub fn record_launch_posture(&mut self, posture: &LaunchPosture) -> Result<(), StoreError> {
        let list = |items: &Vec<String>| {
            Value::Array(
                items
                    .iter()
                    .map(|i| Value::String(header_safe(i)))
                    .collect(),
            )
        };
        let mut next = self.state.clone();
        for (key, value) in [
            (
                EXTRA_PROTECTIONS_ABSENT,
                posture.protections_absent.as_ref().map(list),
            ),
            (EXTRA_EGRESS_ALLOW, posture.egress_allow.as_ref().map(list)),
            (
                EXTRA_AUTH,
                posture
                    .auth
                    .as_deref()
                    .map(|a| Value::String(header_safe(a))),
            ),
        ] {
            match value {
                Some(value) => {
                    next.extra.insert(key.to_owned(), value);
                }
                None => {
                    next.extra.remove(key);
                }
            }
        }
        self.commit(next, &[], Regen::Always)
    }

    /// Log a `RUN <event> k=v ...` line that changes no state. `event` is static, so the driver
    /// cannot name one; values are made header-safe. Launcher-side only.
    pub fn log_launcher_event(
        &mut self,
        event: &'static str,
        kv: Vec<(&'static str, Option<String>)>,
    ) -> Result<(), StoreError> {
        let kv = kv
            .into_iter()
            .map(|(key, value)| {
                (
                    key,
                    value.map(|v| header_safe(&v)).filter(|v| !v.is_empty()),
                )
            })
            .collect();
        let entry = LogEntry::run(event, kv);
        self.commit(self.state.clone(), &[entry], Regen::Always)
    }

    /// `extra.active_seconds` is exact; `caps.wall_clock_min.used` is its display form in minutes.
    /// Caps compare the unrounded seconds. Non-finite or negative is clamped to `0`.
    pub fn record_active_seconds(&mut self, secs: f64) -> Result<(), StoreError> {
        let secs = if secs.is_finite() && secs > 0.0 {
            secs
        } else {
            0.0
        };
        let mut next = self.state.clone();
        next.extra
            .insert(EXTRA_ACTIVE_SECONDS.to_owned(), json!(secs));
        next.caps.wall_clock_min.used = (secs / 60.0 * 10.0).round() / 10.0;
        self.commit(next, &[], Regen::HeartbeatOnly)
    }

    /// Record a push, replacing any earlier record, and give a push-parked run its status back
    /// ([`lift_push_park`](Self::lift_push_park)). Launcher-side only.
    pub fn record_push(&mut self, record: &PushRecord) -> Result<(), StoreError> {
        let mut next = self.state.clone();
        next.extra.insert(EXTRA_PUSH.to_owned(), push_value(record));
        restore_before_push_park(&mut next);
        let short: String = record.sha.chars().take(12).collect();
        let entry = LogEntry::run(
            "push",
            vec![
                ("dest", Some(header_safe(&record.dest))),
                ("sha", Some(header_safe(&short))),
                ("outcome", Some(header_safe(&record.outcome))),
                (
                    "not_scanned",
                    record.not_scanned.as_deref().map(header_safe),
                ),
            ],
        );
        self.commit(next, &[entry], Regen::Always)
    }

    /// Set `push.pr` and log it; without a `push` record nothing is written. Launcher-side only.
    pub fn record_pr(&mut self, url: &str) -> Result<(), StoreError> {
        let mut next = self.state.clone();
        let Some(Value::Object(push)) = next.extra.get_mut(EXTRA_PUSH) else {
            return Ok(());
        };
        push.insert("pr".to_owned(), json!(url));
        let entry = LogEntry::run("pr", vec![("url", Some(header_safe(url)))]);
        self.commit(next, &[entry], Regen::Always)
    }

    /// Park the run because the push step refused its work, even over a driver `RUN end`, so
    /// held-back work does not read as finished. The status from before the first refusal is kept
    /// for [`lift_push_park`](Self::lift_push_park). Writes no LOG line.
    pub fn park_after_push(&mut self, reason: &str) -> Result<(), StoreError> {
        let reason = clean_reason(reason);
        let mut next = self.state.clone();
        if !parked_by_push(&next) {
            next.extra.insert(
                EXTRA_BEFORE_PUSH_PARK.to_owned(),
                json!({"status": next.status.as_str(), "status_reason": next.status_reason}),
            );
        }
        next.status = RunStatus::Parked;
        next.status_reason = Some(reason);
        self.commit(next, &[], Regen::Always)
    }

    /// Restore the status from before a push park; writes nothing for any other run or when none
    /// was kept. Launcher-side only.
    pub fn lift_push_park(&mut self) -> Result<(), StoreError> {
        let mut next = self.state.clone();
        if !restore_before_push_park(&mut next) {
            return Ok(());
        }
        self.commit(next, &[], Regen::Always)
    }

    /// `None` on failure or non-hex output: the value reaches a LOG header.
    fn git_base(&self) -> Option<String> {
        let raw = crate::state_reader::git_ops::git_read_raw_within(
            &self.project,
            &["rev-parse", "--short", "HEAD"],
            DISPATCH_GIT_BUDGET,
        )?;
        let hash = raw.trim();
        (!hash.is_empty() && hash.len() <= 40 && hash.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hash.to_owned())
    }
}

/// The driver cannot fake the prefix (its reasons are stored as `driver:<reason>`), and
/// `begin_launch` clears the reason.
fn stopped_by_cap(state: &RunState) -> bool {
    state.status == RunStatus::Stopped
        && state
            .status_reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with(CAP_REASON_PREFIX))
}

fn parked_by_push(state: &RunState) -> bool {
    state.status == RunStatus::Parked
        && state
            .status_reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with(PUSH_REFUSED_PREFIX))
}

/// `false` when there is nothing to undo. Only a finished run is pushed, so any other earlier
/// status is not believed.
fn restore_before_push_park(next: &mut RunState) -> bool {
    if !parked_by_push(next) {
        return false;
    }
    let Some(before) = next.extra.get(EXTRA_BEFORE_PUSH_PARK) else {
        return false;
    };
    let text = |key: &str| before.get(key).and_then(Value::as_str).map(str::to_owned);
    let status = RunStatus::from_word(&text("status").unwrap_or_default());
    if !matches!(
        status,
        RunStatus::Done | RunStatus::Parked | RunStatus::Stopped
    ) {
        return false;
    }
    next.status_reason = text("status_reason");
    next.status = status;
    next.extra.remove(EXTRA_BEFORE_PUSH_PARK);
    true
}

fn push_value(record: &PushRecord) -> Value {
    let mut object = Map::new();
    object.insert("at".to_owned(), json!(record.at));
    object.insert("dest".to_owned(), json!(record.dest));
    object.insert("sha".to_owned(), json!(record.sha));
    object.insert("outcome".to_owned(), json!(record.outcome));
    if let Some(pr) = &record.pr {
        object.insert("pr".to_owned(), json!(pr));
    }
    if let Some(not_scanned) = &record.not_scanned {
        object.insert("not_scanned".to_owned(), json!(not_scanned));
    }
    Value::Object(object)
}

/// Apply one validated event to `next` and describe its LOG line.
fn apply_event(
    next: &mut RunState,
    event: ValidatedEvent,
    now: &str,
    budget: Option<i64>,
    base: Option<String>,
) -> LogEntry {
    match event {
        ValidatedEvent::Start {
            mode,
            loop_mode,
            session,
        } => LogEntry::run(
            "start",
            vec![
                ("mode", Some(mode)),
                ("loop_mode", loop_mode),
                ("session", session),
            ],
        ),
        ValidatedEvent::Reconcile { found } => {
            LogEntry::run("reconcile", vec![("found", Some(found.to_string()))])
        }
        ValidatedEvent::Dispatched {
            item,
            step,
            round,
            phase,
        } => {
            let record = next.items.entry(item.clone()).or_default();
            record.dispatches = record.dispatches.saturating_add(1);
            if record.first_dispatch_at.is_none() {
                record.first_dispatch_at = Some(now.to_owned());
            }
            if record.state == ItemState::Pending {
                record.state = ItemState::Running;
            }
            let dispatch = format!(
                "{}/{}",
                record.dispatches,
                budget.map_or_else(|| "None".to_owned(), |b| b.to_string())
            );
            next.current = Current {
                item: Some(item.clone()),
                phase: phase.clone(),
                step: Some(step.clone()),
            };
            LogEntry {
                item,
                event: "dispatched",
                kv: vec![
                    ("step", Some(step)),
                    ("base", base),
                    ("round", Some(round.to_string())),
                    ("dispatch", Some(dispatch)),
                    ("phase", phase),
                ],
                detail: Vec::new(),
            }
        }
        ValidatedEvent::Report {
            item,
            status,
            body,
            truncated,
            findings,
        } => {
            if let Some(n) = findings {
                next.items.entry(item.clone()).or_default().findings.push(n);
            }
            LogEntry {
                item,
                event: "report",
                kv: vec![
                    ("status", Some(status)),
                    ("truncated", truncated.then(|| "yes".to_owned())),
                ],
                detail: body,
            }
        }
        ValidatedEvent::Verified {
            item,
            done_when,
            evidence,
        } => LogEntry {
            item,
            event: "verified",
            kv: vec![("done-when", Some(done_when)), ("evidence", Some(evidence))],
            detail: Vec::new(),
        },
        ValidatedEvent::Status {
            item,
            state,
            rule,
            outcome,
        } => {
            let record = next.items.entry(item.clone()).or_default();
            record.state = state;
            record.outcome = outcome.clone();
            LogEntry {
                item,
                event: "status",
                kv: vec![
                    ("state", Some(state.as_str().to_owned())),
                    ("rule", rule),
                    ("outcome", outcome),
                ],
                detail: Vec::new(),
            }
        }
        ValidatedEvent::NeedsHuman { item, question } => LogEntry {
            item,
            event: "needs-human",
            kv: vec![("question", Some(question))],
            detail: Vec::new(),
        },
        ValidatedEvent::Recovered {
            item,
            action,
            reason,
        } => LogEntry {
            item,
            event: "recovered",
            kv: vec![("action", Some(action)), ("reason", Some(reason))],
            detail: Vec::new(),
        },
        ValidatedEvent::End { reason, status } => {
            next.status = status;
            next.status_reason = Some(format!("driver:{reason}"));
            next.ended_by_driver = true;
            LogEntry::run("end", vec![("reason", Some(reason))])
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_name_is_the_uname_nodename() {
        let host = host_name().expect("a host name");
        assert!(!host.is_empty());
        assert!(!host.contains('\0') && !host.contains('\n'), "{host:?}");
    }

    // Linux only: it compares against the kernel's hostname file.
    #[cfg(target_os = "linux")]
    #[test]
    fn host_name_on_linux_matches_the_kernel_hostname() {
        let file = std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|s| s.trim().to_owned())
            .unwrap_or_default();
        if !file.is_empty() {
            assert_eq!(host_name().as_deref(), Some(file.as_str()));
        }
    }

    use super::*;
    use crate::driver::lock::{acquire_at_with_retry, run_lock_path, ACQUIRE_RETRY_BUDGET};

    fn open(dir: &Path) -> RunStore {
        let run_dir = dir.join(".planning/meta-manager/drivers/r28");
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("DIRECTION.md"), "# Driver direction: t\n").unwrap();
        let lock = acquire_at_with_retry(
            &run_lock_path(&run_dir),
            "r28",
            std::process::id(),
            ACQUIRE_RETRY_BUDGET,
        )
        .unwrap();
        RunStore::open(&run_dir, dir, lock).unwrap()
    }

    /// A run dir with the run lock taken, ready for a planted `state.json`.
    fn run_dir_and_lock(dir: &Path) -> (PathBuf, RunLock) {
        let run_dir = dir.join(".planning/meta-manager/drivers/r28");
        fs::create_dir_all(&run_dir).unwrap();
        let lock = acquire_at_with_retry(
            &run_lock_path(&run_dir),
            "r28",
            std::process::id(),
            ACQUIRE_RETRY_BUDGET,
        )
        .unwrap();
        (run_dir, lock)
    }

    fn finished(dir: &Path) -> RunStore {
        let mut store = open(dir);
        store.begin_launch(LaunchSpec::default()).unwrap();
        store.state.status = RunStatus::Done;
        store.state.status_reason = Some("all-done".to_owned());
        store
    }

    fn a_push() -> PushRecord {
        PushRecord {
            at: "2026-12-23T00:00:00Z".to_owned(),
            dest: "refs/heads/gsd-auto/p/r28".to_owned(),
            sha: "a".repeat(40),
            outcome: "pushed".to_owned(),
            pr: None,
            not_scanned: None,
        }
    }

    #[test]
    fn a_push_park_is_lifted_to_the_status_before_the_first_refusal() {
        for by_push in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = finished(dir.path());
            store
                .park_after_push("push-refused:planted_git_config")
                .unwrap();
            store
                .park_after_push("push-refused:secret_detected")
                .unwrap();
            assert_eq!(store.state().status, RunStatus::Parked);
            assert_eq!(
                store.state().status_reason.as_deref(),
                Some("push-refused:secret_detected")
            );
            if by_push {
                store.record_push(&a_push()).unwrap();
            } else {
                store.lift_push_park().unwrap();
            }
            assert_eq!(store.state().status, RunStatus::Done, "{by_push}");
            assert_eq!(store.state().status_reason.as_deref(), Some("all-done"));
            assert!(!store.state().extra.contains_key(EXTRA_BEFORE_PUSH_PARK));
        }
    }

    #[test]
    fn a_push_park_without_a_usable_earlier_status_stays() {
        for before in [None, Some(json!({"status": "polishing"})), Some(json!(1))] {
            let dir = tempfile::tempdir().unwrap();
            let mut store = finished(dir.path());
            // No kept status, then a word this build does not know.
            store.state.status = RunStatus::Parked;
            store.state.status_reason = Some("push-refused:secret_detected".to_owned());
            if let Some(before) = &before {
                store
                    .state
                    .extra
                    .insert(EXTRA_BEFORE_PUSH_PARK.to_owned(), before.clone());
            }
            store.lift_push_park().unwrap();
            store.record_push(&a_push()).unwrap();
            assert_eq!(store.state().status, RunStatus::Parked, "{before:?}");
        }
    }

    #[test]
    fn a_push_park_is_forgotten_by_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = finished(dir.path());
        store
            .park_after_push("push-refused:secret_detected")
            .unwrap();
        store.begin_launch(LaunchSpec::default()).unwrap();
        assert!(!store.state().extra.contains_key(EXTRA_BEFORE_PUSH_PARK));
        // A park of another kind is not a push's to lift.
        store.state.status = RunStatus::Parked;
        store.state.status_reason = Some("quota".to_owned());
        store.record_push(&a_push()).unwrap();
        assert_eq!(store.state().status, RunStatus::Parked);
    }

    fn valid_state_bytes() -> Vec<u8> {
        serde_json::to_vec_pretty(&RunState::new("r28", "/p", "2026-10-28T00:00:00Z")).unwrap()
    }

    /// The `CorruptState` detail of an open, or a description of what happened.
    fn open_outcome(run_dir: &Path, project: &Path, lock: RunLock) -> Result<(), String> {
        match RunStore::open(run_dir, project, lock) {
            Ok(_) => Ok(()),
            Err(StoreError::CorruptState { detail }) => Err(detail),
            Err(other) => Err(format!("not CorruptState: {other}")),
        }
    }

    #[test]
    fn a_symlinked_state_json_is_refused_and_its_target_is_untouched() {
        let td = tempfile::TempDir::new().unwrap();
        let other = tempfile::TempDir::new().unwrap();
        let (run_dir, lock) = run_dir_and_lock(td.path());
        let target = other.path().join("state.json");
        let bytes = valid_state_bytes();
        fs::write(&target, &bytes).unwrap();
        std::os::unix::fs::symlink(&target, run_dir.join(STATE_FILE)).unwrap();

        let detail = open_outcome(&run_dir, td.path(), lock)
            .expect_err("a symlinked state.json is refused as CorruptState");

        assert!(detail.contains("not a regular file"), "detail: {detail}");
        assert_eq!(fs::read(&target).unwrap(), bytes, "the target is untouched");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_fifo_state_json_is_refused_without_blocking() {
        use crate::state_reader::driver_frontmatter::fifo_test_support::{mkfifo, within_5s};
        let td = tempfile::TempDir::new().unwrap();
        let (run_dir, lock) = run_dir_and_lock(td.path());
        mkfifo(&run_dir.join(STATE_FILE));
        let project = td.path().to_owned();

        let outcome = within_5s(move || open_outcome(&run_dir, &project, lock));

        let detail = outcome.expect_err("a FIFO state.json is refused as CorruptState");
        assert!(detail.contains("not a regular file"), "detail: {detail}");
    }

    #[test]
    fn a_state_json_over_the_cap_is_refused_and_one_at_the_cap_opens() {
        use crate::state_reader::driver_frontmatter::DIRECTION_READ_MAX_BYTES;
        let td = tempfile::TempDir::new().unwrap();
        let cap = usize::try_from(DIRECTION_READ_MAX_BYTES).unwrap();
        let padded = |len: usize| {
            let mut bytes = valid_state_bytes();
            assert!(bytes.len() < len);
            bytes.resize(len, b' ');
            bytes
        };

        let (run_dir, lock) = run_dir_and_lock(td.path());
        fs::write(run_dir.join(STATE_FILE), padded(cap + 1)).unwrap();
        let detail = open_outcome(&run_dir, td.path(), lock)
            .expect_err("a state.json over the cap is refused as CorruptState");
        assert!(detail.contains("larger than"), "detail: {detail}");
        assert_eq!(
            fs::metadata(run_dir.join(STATE_FILE)).unwrap().len(),
            DIRECTION_READ_MAX_BYTES + 1,
            "the refused file is left as it was"
        );

        let td = tempfile::TempDir::new().unwrap();
        let (run_dir, lock) = run_dir_and_lock(td.path());
        fs::write(run_dir.join(STATE_FILE), padded(cap)).unwrap();
        open_outcome(&run_dir, td.path(), lock).expect("a state.json of exactly the cap opens");
    }

    #[test]
    fn end_launch_keeps_the_status_and_disconnects_the_connections() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store
            .begin_launch(LaunchSpec {
                launcher_mode: "bwrap-scope".to_owned(),
                ..LaunchSpec::default()
            })
            .unwrap();
        assert!(store
            .state()
            .connections
            .iter()
            .any(|c| c.state == "connected"));
        let status = store.state().status.clone();

        store.end_launch(Some(143)).unwrap();

        assert_eq!(store.state().status, status);
        assert!(store
            .state()
            .connections
            .iter()
            .all(|c| c.state != "connected"));
        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(
            log.trim_end()
                .ends_with("RUN | launch-end | rc=143 | status=running"),
            "{log}"
        );
    }

    #[test]
    fn trip_cap_logs_the_kill_line_and_stops_the_run_with_the_cap_as_reason() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.begin_launch(LaunchSpec::default()).unwrap();

        store.trip_cap("gap_rounds", "4", "2").unwrap();

        assert_eq!(store.state().status, RunStatus::Stopped);
        assert_eq!(
            store.state().status_reason.as_deref(),
            Some("launcher-cap:gap_rounds")
        );
        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(
            log.trim_end().ends_with(
                "RUN | cap-tripped | cap=gap_rounds | used=4 | limit=2 | action=kill-scope"
            ),
            "{log}"
        );
        let state: Value =
            serde_json::from_slice(&fs::read(store.run_dir.join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(state["status"], "stopped");
    }

    #[test]
    fn trip_cap_cleans_values_that_would_break_a_log_header() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.trip_cap("wall|clock", "1\n2", "3").unwrap();
        let log = fs::read_to_string(store.log_path()).unwrap();
        let line = log.lines().find(|l| l.contains("cap-tripped")).unwrap();
        assert!(
            line.contains("cap=wall clock | used=1 2 | limit=3"),
            "{line}"
        );
    }

    #[test]
    fn the_launcher_key_writer_refuses_every_typed_run_state_field() {
        // The refusal list must cover exactly the serialized fields of `RunState`.
        let serialized = serde_json::to_value(RunState::default()).unwrap();
        let mut fields: Vec<&str> = serialized
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut listed = RUN_STATE_FIELDS.to_vec();
        fields.sort_unstable();
        listed.sort_unstable();
        assert_eq!(fields, listed);

        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        for field in RUN_STATE_FIELDS {
            let err = store.set_launcher_key(field, Value::Null).unwrap_err();
            assert!(matches!(err, StoreError::Io { .. }), "{field}: {err}");
        }
        assert_eq!(store.state().status, RunStatus::Starting, "nothing changed");
    }

    #[test]
    fn a_launcher_key_is_written_and_survives_a_reopen() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.set_launcher_key("auth_relaunches", json!(2)).unwrap();
        assert_eq!(store.state().extra["auth_relaunches"], json!(2));
        let on_disk: Value =
            serde_json::from_slice(&fs::read(store.run_dir.join(STATE_FILE)).unwrap()).unwrap();
        assert_eq!(on_disk["auth_relaunches"], json!(2));
    }

    #[test]
    fn record_active_seconds_keeps_exact_seconds_and_shows_rounded_minutes() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());

        store.record_active_seconds(3.0).unwrap();
        assert_eq!(store.state().extra[EXTRA_ACTIVE_SECONDS], json!(3.0));
        // 3 s = 0.05 min; one decimal, half away from zero -> 0.1.
        assert_eq!(store.state().caps.wall_clock_min.used, 0.1);

        store.record_active_seconds(2.9).unwrap();
        assert_eq!(store.state().caps.wall_clock_min.used, 0.0);
        assert_eq!(store.state().extra[EXTRA_ACTIVE_SECONDS], json!(2.9));

        store.record_active_seconds(754.0).unwrap();
        assert_eq!(store.state().caps.wall_clock_min.used, 12.6);

        // Garbage never poisons the state.
        store.record_active_seconds(f64::NAN).unwrap();
        assert_eq!(store.state().extra[EXTRA_ACTIVE_SECONDS], json!(0.0));
        store.record_active_seconds(-5.0).unwrap();
        assert_eq!(store.state().caps.wall_clock_min.used, 0.0);
    }

    #[test]
    fn log_launcher_event_writes_one_clean_line_and_changes_no_state() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.begin_launch(LaunchSpec::default()).unwrap();
        let before = store.state().clone();

        store
            .log_launcher_event(
                "auth-relaunch",
                vec![
                    ("attempt", Some("1".to_owned())),
                    ("source", Some("ho|st\nx".to_owned())),
                    ("gone", None),
                ],
            )
            .unwrap();

        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(
            log.lines()
                .any(|l| l.ends_with("RUN | auth-relaunch | attempt=1 | source=ho st x")),
            "{log}"
        );
        assert_eq!(store.state().status, before.status);
        assert_eq!(store.state().launches, before.launches);
        assert_eq!(store.state().caps, before.caps);
    }

    #[test]
    fn a_parked_terminal_status_is_recorded_with_its_reason() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.begin_launch(LaunchSpec::default()).unwrap();

        let outcome = store
            .set_terminal(
                TerminalStatus::Parked,
                "rate-limit: window=five_hour resets_at=unknown",
            )
            .unwrap();

        assert_eq!(outcome, TerminalOutcome::Applied);
        assert_eq!(store.state().status, RunStatus::Parked);
        assert!(store.state().status.is_terminal());
        let log = fs::read_to_string(store.log_path()).unwrap();
        assert!(
            log.contains("RUN | launch-end | status=parked | reason=rate-limit: window=five_hour"),
            "{log}"
        );
    }

    #[test]
    fn record_active_seconds_writes_no_log_line() {
        let td = tempfile::TempDir::new().unwrap();
        let mut store = open(td.path());
        store.begin_launch(LaunchSpec::default()).unwrap();
        let before = fs::read_to_string(store.log_path()).unwrap();
        store.record_active_seconds(30.0).unwrap();
        assert_eq!(fs::read_to_string(store.log_path()).unwrap(), before);
    }
}
