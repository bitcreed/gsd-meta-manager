//! The adapter seam for runtime-specific knowledge. Adapters report facts, never verdicts:
//! [`crate::agents::classify_liveness`] alone classifies.
//! Adding a runtime: one module implementing [`AgentAdapter`], plus a `pub mod` line and one in
//! [`registered_adapters`] here.
//! Failure is data: report nothing rather than panic (`catch_unwind` is only defense in depth).

pub mod claude;

use std::path::Path;
use std::time::SystemTime;

use super::worktrees::CoreWorktree;
use super::AgentLiveness;
use crate::text::Untrusted;

/// What the core found, handed read-only to every adapter.
#[derive(Debug, Clone)]
pub struct CoreSnapshot<'a> {
    pub project_root: &'a Path,
    /// The main worktree's path as git reported it, when git answered.
    pub main_worktree: Option<&'a Path>,
    /// [`AdapterReport::per_worktree`] indexes this.
    pub worktrees: &'a [CoreWorktree],
    /// The scan's clock, so an adapter never reads the time itself.
    pub now: SystemTime,
}

/// A sub-agent an adapter observed — nested under a worktree agent, or with no
/// worktree of its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChildAgent {
    /// The runtime's agent type, e.g. `gsd-executor`.
    pub agent_type: Option<Untrusted>,
    /// The runtime's one-line description of the agent's task.
    pub description: Option<Untrusted>,
    /// The most recent activity the adapter could observe (a transcript mtime).
    pub last_activity: Option<SystemTime>,
    pub ended: bool,
    /// Adapters leave this at its default; the core overwrites it.
    pub liveness: AgentLiveness,
}

/// What one adapter observed about one worktree. FACTS only — no liveness.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enrichment {
    /// The runtime's agent type, e.g. `gsd-executor`.
    pub agent_type: Option<Untrusted>,
    /// The runtime's one-line description of the agent's task.
    pub description: Option<Untrusted>,
    /// The most recent activity the adapter could observe (a transcript mtime).
    pub last_activity: Option<SystemTime>,
    pub ended: bool,
    /// Whether the runtime released the worktree's lock, in its own lock
    /// semantics; `None` when the adapter cannot say.
    pub lock_released: Option<bool>,
    pub children: Vec<ChildAgent>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdapterReport {
    /// `(index into CoreSnapshot::worktrees, facts)`. An out-of-range index is
    /// ignored; the first adapter to claim an index wins.
    pub per_worktree: Vec<(usize, Enrichment)>,
    /// Agents with no worktree of their own; the core keeps only the live ones.
    pub worktreeless: Vec<ChildAgent>,
}

/// One agent runtime's view of a project.
pub trait AgentAdapter: Send + Sync {
    /// A short, stable name shown on the rows this adapter enriched.
    fn name(&self) -> &'static str;
    /// Report facts about `snap`'s worktrees. Must not panic, write, or spawn.
    fn enrich(&self, snap: &CoreSnapshot<'_>) -> AdapterReport;
}

/// Every adapter this build ships, in registration order (first claim wins).
pub fn registered_adapters() -> Vec<Box<dyn AgentAdapter>> {
    vec![Box::new(claude::ClaudeCodeAdapter::from_env())]
}
