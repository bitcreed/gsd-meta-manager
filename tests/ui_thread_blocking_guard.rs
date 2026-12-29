//! No code on the UI thread may block: one slow call freezes every key and the screen.
//!
//! This test reads the production code that runs on the UI thread unless it is handed off
//! ([`SCANNED`]), and reports calls that touch files, start or wait for
//! processes, wait for a lock or a channel, or sleep. Code inside a hand-off
//! ([`source::HANDOFFS`]) is spared, except for the closures in it that get the app's state
//! back: those run on the UI thread again. That is the answer of a job, a boxed closure with
//! an argument of any name (`Box::new(move |_| ...)`), and every closure whose argument is
//! called `ctx`, `cache` or `app`.
//!
//! It is a lint, not a proof. It sees the calls named here and nothing behind a helper it
//! does not know. A new helper that blocks belongs in [`HELPERS`]: its own body may block
//! then, and each caller has to hand it off.
//!
//! When it reports a line, move the call into `AppContext::run_in_background`
//! (`src/background.rs`). [`ALLOWED`] is for calls that cannot block for long or cannot
//! move, each with its reason.

#[path = "common/source.rs"]
mod source;

use source::{blank_literals, find_all, functions, handed_off, sources, without_tests};
use std::ops::Range;

/// The files and directories that are looked at.
const SCANNED: &[&str] = &[
    "src/app.rs",
    "src/loader.rs",
    "src/startup.rs",
    "src/state_reader/summary.rs",
    "src/ui",
];

/// Calls that block.
const CALLS: &[&str] = &[
    "fs::",
    "File::open(",
    "File::create(",
    "OpenOptions::",
    ".exists()",
    ".try_exists()",
    ".is_file()",
    ".is_dir()",
    ".is_symlink()",
    ".metadata()",
    ".symlink_metadata()",
    ".canonicalize()",
    ".read_dir()",
    ".read_link()",
    ".read_to_string(",
    ".read_to_end(",
    ".write_all(",
    "Command::new(",
    ".output()",
    ".status()",
    ".spawn()",
    ".wait()",
    ".lock()",
    ".recv()",
    ".recv_timeout(",
    ".blocking_recv(",
    ".block_on(",
    "thread::sleep(",
    "UnixStream::",
    "TcpStream::",
];

/// Functions of this crate that block. Those in the scanned files may do so in their own
/// body; the calls to all of them must be handed off.
const HELPERS: &[&str] = &[
    "active_workstream_is_set(",
    "add_project(",
    "add_project_unchecked(",
    "alias_of_root(",
    "apply_to_project(",
    "backlog_dirs(",
    "backlog_edit_target(",
    "backlog_for(",
    "backlog_spec(",
    "changed_config(",
    "clipboard_probes(",
    "config_stamp(",
    "create_project(",
    "detect_gsd_install(",
    "discover_all_milestones(",
    "find_phase_dir_with(",
    "fingerprint(",
    "is_prunable_worktree_entry(",
    "launch_preflight(",
    "list_docs_dir(",
    "load_backlog_content(",
    "load_config(",
    "load_config_file(",
    "load_config_pruning_worktrees(",
    "load_queue(",
    "of_defaults(",
    "on_path(",
    "oneoff_tail_loop(",
    "parse_backlog_items(",
    "parse_project_state(",
    "phase_dir_argument(",
    "phase_dir_rivals(",
    "planning_dir_gitignored(",
    "prune_worktree_entries(",
    "read_bounded(",
    "read_capped(",
    "read_config_file(",
    "read_documents(",
    "read_job(",
    "read_listed(",
    "read_log_delta(",
    "read_md_file(",
    "read_owner_digest(",
    "read_owner_file(",
    "read_summary(",
    "record_opt_in(",
    "release_map_badges(",
    "resolve_active_phase_dir(",
    "resolve_launcher(",
    "resolve_user_gsd_tools(",
    "run_ack(",
    "run_ack_within(",
    "run_config_calls(",
    "run_config_calls_with(",
    "save_config(",
    "save_config_file(",
    "save_global_config(",
    "save_project_config(",
    "save_queue(",
    "subdirectories(",
    "tab_complete_path(",
    "take_fingerprints(",
    "try_load_queue(",
    "update_config(",
];

/// `(file, function, reason)`: functions that may make a blocking call on the UI thread.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "src/app.rs",
        "new",
        "reads the registry before the first frame",
    ),
    (
        "src/app.rs",
        "from_config",
        "stamps the registry before the first frame",
    ),
    (
        "src/startup.rs",
        "resolve_launch",
        "finds the project to open before the first frame",
    ),
    (
        "src/startup.rs",
        "resolve_or_register",
        "registers the project to open before the first frame",
    ),
    (
        "src/loader.rs",
        "state",
        "the lock of the loader's queue, held to move entries and never while a project is \
         read",
    ),
    (
        "src/app.rs",
        "editor_command",
        "one stat of the program in $VISUAL or $EDITOR, right before it takes the terminal",
    ),
    (
        "src/app.rs",
        "request_oneoff_command",
        "the lock of a small map that is never held across file access or a process",
    ),
    (
        "src/app.rs",
        "stop_oneoff_work",
        "the lock of the same small map, after the main loop has ended",
    ),
    (
        "src/app.rs",
        "deliver",
        "the lock of the same small map, taken by the command's own background task",
    ),
    (
        "src/ui/screens/detail.rs",
        "waves_edit",
        "in a closure that the job a few lines below calls",
    ),
    (
        "src/ui/screens/owner_actions.rs",
        "ack_request",
        "returns the closure that reads; the caller runs it in a job",
    ),
    (
        "src/ui/screens/owner_actions.rs",
        "ack_recheck",
        "returns the closure that reads; the caller runs it in a job",
    ),
    (
        "src/ui/screens/owner_settle.rs",
        "resolve_draft",
        "returns the closure that reads; the caller runs it in a job",
    ),
    (
        "src/ui/screens/owner_settle.rs",
        "settle_recheck",
        "returns the closure that reads; the caller runs it in a job",
    ),
];

/// Fewer scanned lines than this mean that the scan is broken.
const MIN_LINES: usize = 25_000;

struct Finding {
    file: String,
    function: String,
    call: &'static str,
    line: usize,
}

impl Finding {
    fn is_in(&self, list: &[(&str, &str, &str)]) -> bool {
        list.iter()
            .any(|(file, function, _)| self.file == *file && self.function == *function)
    }
}

/// The blocking calls on the UI thread in `source`, and how many lines were looked at.
fn scan(file: &str, source: &str) -> (Vec<Finding>, usize) {
    let code = without_tests(blank_literals(source));
    let functions = functions(&code);
    let (away, back) = handed_off(&code);
    // The innermost range around a call says where it runs.
    let around = |ranges: &[Range<usize>], at: usize| {
        let inner = ranges.iter().filter(|range| range.contains(&at));
        inner.map(|range| range.start).max()
    };
    let mut found = Vec::new();
    let names = CALLS.iter().chain(HELPERS);
    for (call, at) in
        names.flat_map(|call| find_all(&code, call).into_iter().map(move |at| (*call, at)))
    {
        let inside = functions.iter().filter(|(_, body)| body.contains(&at));
        let Some((function, body)) = inside.max_by_key(|(_, body)| body.start) else {
            continue; // an import or a constant
        };
        let defines = code[..at].ends_with("fn ");
        let is_helper = HELPERS
            .iter()
            .any(|helper| helper.trim_end_matches('(') == function);
        let is_away = around(&away, at) > around(&back, at);
        let rest = code[at + call.len()..body.end].trim_start();
        if !defines && !is_helper && !is_away && !rest.starts_with(".await") {
            found.push(Finding {
                file: file.to_string(),
                function: function.clone(),
                call,
                line: code[..at].matches('\n').count() + 1,
            });
        }
    }
    let lines = code.lines().filter(|line| !line.trim().is_empty()).count();
    (found, lines)
}

fn scan_the_ui() -> (Vec<Finding>, usize) {
    let mut findings = Vec::new();
    let mut lines = 0;
    for (file, source) in sources(SCANNED) {
        // Compiled for tests only.
        if file.ends_with("render_escape_guard.rs") {
            continue;
        }
        let (found, scanned) = scan(&file, &source);
        findings.extend(found);
        lines += scanned;
    }
    (findings, lines)
}

#[test]
fn no_blocking_call_runs_on_the_ui_thread() {
    let (findings, lines) = scan_the_ui();
    let reported: Vec<String> = findings
        .iter()
        .filter(|finding| !finding.is_in(ALLOWED))
        .map(|f| format!("{}:{} in {}: {}", f.file, f.line, f.function, f.call))
        .collect();
    assert!(
        reported.is_empty(),
        "these calls can freeze the screen; hand them off with \
         AppContext::run_in_background:\n{}",
        reported.join("\n")
    );
    assert!(lines >= MIN_LINES, "only {lines} lines were scanned");
}

#[test]
fn no_allowlist_entry_is_stale() {
    let (findings, _) = scan_the_ui();
    for (file, function, _) in ALLOWED {
        assert!(
            findings.iter().any(|f| f.is_in(&[(file, function, "")])),
            "{function} in {file} blocks no more: remove its entry"
        );
    }
    let all = sources(&["src"]);
    for helper in HELPERS {
        let definition = format!("fn {}", helper.trim_end_matches('('));
        assert!(
            all.iter().any(|(_, source)| find_all(source, &definition)
                .iter()
                .any(|at| source[at + definition.len()..].starts_with(['(', '<']))),
            "there is no function {helper} any more"
        );
    }
}

#[test]
fn the_scanner_reports_a_planted_call_and_spares_a_handed_off_one() {
    let source = r##"
        use std::fs::read;
        fn on_key(&mut self, ctx: &mut AppContext) -> ScreenAction {
            // std::fs::read("in a comment")
            let text = "std::fs::read(\"in a string\")";
            let brace = ['{', '\'', '"'];
            let raw = r#"" fs::read( { "#;
            std::fs::write(path, text);
            ctx.run_in_background(SAVE, move || {
                let saved = std::fs::write(path, text);
                Box::new(move |ctx| {
                    let again = path.exists();
                    ctx.run_in_background(SAVE, move || std::fs::remove_file(path));
                    ScreenAction::None
                })
            })
        }
        async fn load() {
            tokio::process::Command::new("git").output().await;
            child.wait().await;
        }
        #[cfg(test)]
        #[allow(dead_code)]
        fn helper() { std::fs::read(path); }
        fn last() -> Result<(), Error> { path.is_file(); }
        #[cfg(test)]
        mod tests { fn t() { std::fs::read(path); } }
        fn silent(ctx: &mut AppContext) {
            ctx.run_in_background(LOOK, move || {
                let seen = path.exists();
                Box::new(move |_| path.is_dir())
            });
            ctx.run_in_background(LOOK, || Box::new(|_| path.is_symlink()));
            ctx.run_in_background(LOOK, || {
                Box::new(move |state: &mut AppContext| {
                    state.note(path.metadata());
                    ScreenAction::None
                })
            });
            ctx.run_in_background(LOOK, || Box::new(move || path.read_link()));
        }
    "##;
    let (found, _) = scan("x.rs", source);
    let mut found: Vec<_> = found
        .iter()
        .map(|f| (f.line, f.function.as_str(), f.call))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            (8, "on_key", "fs::"),
            (12, "on_key", ".exists()"),
            (19, "load", "Command::new("),
            (25, "last", ".is_file()"),
            (31, "silent", ".is_dir()"),
            (33, "silent", ".is_symlink()"),
            (36, "silent", ".metadata()"),
        ]
    );
}
