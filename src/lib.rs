pub mod action;
pub mod agents;
pub mod app;
pub mod archive;
/// The one temp-file-and-rename writer.
mod atomic_file;
/// Hands file, lock and child-process work off the UI thread.
pub mod background;
/// A read-only external command's stdout within a wall-clock budget (Phase 25 WR-02).
pub mod bounded_output;
pub mod browser;
pub mod change_tracker;
pub mod cli;
pub mod clipboard;
pub mod config;
/// One GSD config value for many projects: the `config` command and the Config tab's `a`.
pub mod config_apply;
pub mod driver;
/// Run templates for `driver new` and the DIRECTION lint of `driver check` (Phase 29).
pub mod driver_templates;
pub mod driverctl;
pub mod envelope;
pub mod error;
pub mod executor;
/// The `GSDMM_EXPERIMENTAL_FEATURES` startup flag (quick task 260917-fko, D1).
pub mod experimental;
/// The `inbox` document: the owner's open items across projects as schema v1 JSON (Phase 34).
pub mod inbox;
/// The TUI's input reader thread and the shared terminal shell-out helper (quick 261103-tn4).
pub mod input;
pub mod journal;
/// Resolve the CLI's positional `<alias|path>` launch target (quick 260930-vvk).
pub mod launch_target;
/// The sandboxed driver launcher: `driver launch` and what it owns (Phase 28).
pub mod launcher;
/// The TUI's project loader: a priority queue and a small worker pool (quick 261222-ih3).
pub mod loader;
pub mod main_loop;
pub mod multiplexer;
/// One-off sandboxed task dispatch: `task run` and `taskctl report` (quick 261103-f5y).
pub mod oneoff;
pub mod project_creator;
pub mod registry;
pub mod session_detector;
/// The TUI's startup steps: first frame first, the rest in the background (quick 261222-ih3).
pub mod startup;
pub mod state_reader;
/// Shared fixture shape constants; two consts and no behaviour (D-17-5).
pub mod test_support;
pub mod text;
pub mod ui;
pub mod watcher;
