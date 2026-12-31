mod cli_targets;
mod config_cli;
mod driver_cli;
mod driverctl_cli;
mod event;
mod inbox_cli;
mod next_cli;
mod status_cli;
mod task_cli;
mod taskctl_cli;
mod tui;

/// Under `src/`, so Cargo.toml's anchored `exclude` keeps it in the packaged crate.
const AGENT_SKILL: &str = include_str!("agent_skill.md");

use cli_targets::{err_line, out_line};
use event::EventBus;
use gsd_meta_manager::app::App;
use gsd_meta_manager::cli::{Cli, Commands, EnvelopeAction};
use gsd_meta_manager::config::{load_config, save_config, Config};
use gsd_meta_manager::input::run_with_terminal_suspended;
use gsd_meta_manager::launch_target::shell_word;
use gsd_meta_manager::main_loop::{answers_of_landings, pump, warn_if_slow, PumpOutcome, Sources};
use gsd_meta_manager::registry::{add_project, alias_of_root, list_projects, remove_project};
use gsd_meta_manager::text::render_for_terminal;

/// Without `RUST_LOG`: this app's warnings and every error. Errors only would leave freezes and
/// slow updates unlogged.
const DEFAULT_LOG_FILTER: &str = "error,gsd_meta_manager=warn";

fn log_filter(rust_log: Option<String>) -> String {
    rust_log
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_LOG_FILTER.to_string())
}

/// Deliberately fallible: a panicking appender under an unwritable data dir would crash the
/// in-sandbox `driverctl hook`, and that gate then fails open. On `Err` only logging is lost.
fn init_tracing() {
    use tracing_appender::rolling::{RollingFileAppender, Rotation};

    let log_dir = dirs::data_local_dir()
        .map(|d| d.join("gsd-meta-manager"))
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    // The appender looks for old files first, and complains on stderr when there is no
    // folder yet.
    if std::fs::create_dir_all(&log_dir).is_err() {
        return;
    }
    let Ok(file_appender) = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("gsd-meta-manager.log")
        .max_log_files(14)
        .build(&log_dir)
    else {
        return;
    };
    tracing_subscriber::fmt()
        .with_writer(file_appender)
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(log_filter(
            std::env::var("RUST_LOG").ok(),
        )))
        .init();
}

/// `driverctl` is re-entered by the sandboxed driver and hooks, so it is dispatched before tracing,
/// config and runtime, which can fail there. Its exit code is the control.
fn main() -> anyhow::Result<()> {
    let mut cli = Cli::parse_checked();
    // Before `init_tracing`: read-only, writes no log file. A closed pipe is ignored.
    if cli.skill {
        let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), AGENT_SKILL.as_bytes());
        std::process::exit(0);
    }
    match cli.command.take() {
        Some(Commands::Driverctl { action }) => std::process::exit(driverctl_cli::run(action)),
        // Before `init_tracing`: it runs inside the sandbox and must create no log file.
        Some(Commands::Taskctl { action }) => std::process::exit(taskctl_cli::run(action)),
        // Before `init_tracing`: it creates no file and writes no stdout. Its exit code is the
        // driver's.
        Some(Commands::Bridge {
            port,
            sock,
            command,
        }) => {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            std::process::exit(gsd_meta_manager::launcher::bridge::run(
                port, &sock, &command,
            ));
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                let _ = (port, sock, command);
                eprintln!("gsd-meta-manager bridge: needs Linux or macOS");
                std::process::exit(1);
            }
        }
        // Before `init_tracing`, which creates a log file: `next` must write nothing.
        Some(Commands::Next {
            project,
            target_phase,
            ..
        }) => std::process::exit(next_cli::run(
            &project,
            target_phase.as_deref(),
            cli.config.clone(),
        )),
        // Before `init_tracing`: it writes no log file.
        Some(Commands::Status { projects, .. }) => {
            std::process::exit(status_cli::run(&projects, cli.config.clone()))
        }
        // Before `init_tracing`: it writes no log file.
        Some(Commands::Inbox {
            projects,
            json,
            all,
            lane,
            include,
        }) => std::process::exit(inbox_cli::run(
            &projects,
            json,
            all,
            &lane,
            &include,
            cli.config.clone(),
        )),
        other => cli.command = other,
    }

    init_tracing();

    // `driver` is synchronous (std threads), so it runs after tracing and before the runtime.
    match cli.command.take() {
        Some(Commands::Driver { action }) => {
            std::process::exit(driver_cli::run(action, cli.config.clone()))
        }
        // Synchronous, for the reason `driver` is.
        Some(Commands::Task { action }) => {
            std::process::exit(task_cli::run(action, cli.config.clone()))
        }
        // `config` waits for gsd-tools, one project after the other: synchronous too.
        Some(Commands::Config { action }) => {
            std::process::exit(config_cli::run(&action, cli.config.clone()))
        }
        other => cli.command = other,
    }

    color_eyre::install().map_err(|e| anyhow::anyhow!("{}", e))?;

    // Dropped after the runtime and after the terminal is restored.
    let _close = tui::CloseOnEnd;

    let result = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async_main(cli));
    // An error during startup: without this it is printed on the alternate screen and
    // the shell is left in raw mode.
    if tui::is_active() {
        let _ = tui::restore();
    }
    #[cfg(unix)]
    tui::exit_if_interrupted();
    result
}

async fn async_main(cli: Cli) -> anyhow::Result<()> {
    let config_path = cli.config.unwrap_or_else(Config::default_path);

    match cli.command {
        Some(Commands::Add { path, alias }) => {
            let canonical_path = path.canonicalize().unwrap_or(path);
            let alias = alias.unwrap_or_else(|| {
                canonical_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unnamed")
                    .to_string()
            });
            // Folder names come from the file system: escaped in every sentence, and
            // quoted as well in a command to copy.
            let shown_path = render_for_terminal(&canonical_path.display().to_string());
            let path_word = shell_word(&canonical_path.display().to_string());
            // Judged before any function that could create or answer for an identity; a derived
            // alias like a typed one.
            let alias = match gsd_meta_manager::registry::Alias::new(&alias) {
                Ok(alias) => alias,
                Err(refusal) => {
                    err_line(&format!("Error: {refusal}"));
                    err_line(&format!(
                        "Provide an explicit alias: gsd-meta-manager add {path_word} <alias>"
                    ));
                    std::process::exit(1);
                }
            };
            // Stale git-worktree entries are pruned (and the config saved once) before the new
            // entry is judged.
            let (config, _pruned) =
                gsd_meta_manager::registry::load_config_pruning_worktrees(&config_path)?;
            if let Some(registered) = alias_of_root(&config, &canonical_path) {
                err_line(&format!(
                    "Error: this project is already registered as '{}'",
                    render_for_terminal(&registered)
                ));
                std::process::exit(1);
            }
            // Looked up by the raw bytes (an escaped key would miss); the sentence shown is
            // escaped.
            if config.projects.contains_key(alias.as_str()) {
                // One escaping composition for every CLI echo.
                let shown = render_for_terminal(alias.as_str());
                err_line(&format!(
                    "Error: alias '{shown}' already exists. Provide an explicit alias: \
                     gsd-meta-manager add {path_word} <alias>"
                ));
                std::process::exit(1);
            }
            let mut config = config;
            // RAW into `add_project`: that is the value becoming the key.
            if let Err(e) = add_project(&mut config, &alias, &canonical_path) {
                // A linked worktree is refused with the main one to add instead; both paths are
                // from the file system, hence escaped.
                if let Some(refusal) =
                    e.downcast_ref::<gsd_meta_manager::registry::LinkedWorktreeRefusal>()
                {
                    err_line(&format!(
                        "Error: {}",
                        render_for_terminal(&refusal.to_string())
                    ));
                    err_line(&format!(
                        "Register the main worktree instead: gsd-meta-manager add {}",
                        shell_word(&refusal.main_worktree.display().to_string())
                    ));
                    std::process::exit(1);
                }
                // The other refusals name the path as well.
                err_line(&format!("Error: {}", render_for_terminal(&e.to_string())));
                std::process::exit(1);
            }
            save_config(&config, &config_path)?;
            // Read by a person, so escaped.
            out_line(&format!(
                "Added project '{}' at {shown_path}",
                render_for_terminal(alias.as_str())
            ));
        }
        // Deliberately the one raw alias consumer: removal creates nothing and must match entries
        // an older build registered, or a bad one is permanent. `registry::LegacyRegistryKey` has
        // no `Display`, so it cannot be echoed unescaped.
        Some(Commands::Remove { alias }) => {
            let key = gsd_meta_manager::registry::LegacyRegistryKey::from_argv(alias);
            let mut config = load_config(&config_path)?;
            // The key goes in whole, so the raw lookup happens inside `remove_project` and its
            // failure message cannot echo it unescaped.
            if let Err(e) = remove_project(&mut config, &key) {
                err_line(&format!(
                    "Error: {e} (registered aliases: gsd-meta-manager list)"
                ));
                std::process::exit(1);
            }
            save_config(&config, &config_path)?;
            // Escapes both invisible formatting and control characters: a legacy key can carry ANSI
            // codes.
            out_line(&format!("Removed project '{}'", key.escaped_for_display()));
        }
        Some(Commands::List) => {
            // Pruning loader; `remove` deliberately keeps plain `load_config` so `remove agent-…`
            // still finds its entry.
            let (config, _pruned) =
                gsd_meta_manager::registry::load_config_pruning_worktrees(&config_path)?;
            let projects = list_projects(&config);
            if projects.is_empty() {
                out_line("No projects registered. Add one: gsd-meta-manager add <path>");
            } else {
                out_line(&format!("{:<20} {:<50} ADDED", "ALIAS", "PATH"));
                out_line(&"-".repeat(90));
                for (alias, project) in projects {
                    // Escaped, not raw: these are raw `config.projects` keys, where legacy rows
                    // with invisible or control characters arrive (Trojan Source, CVE-2021-42574).
                    out_line(&format!(
                        "{:<20} {:<50} {}",
                        render_for_terminal(alias),
                        render_for_terminal(&project.path.display().to_string()),
                        project.added
                    ));
                }
            }
        }
        // Never reached; the arm keeps the match exhaustive without a wildcard and errors rather
        // than panicking.
        Some(
            Commands::Driverctl { .. }
            | Commands::Taskctl { .. }
            | Commands::Bridge { .. }
            | Commands::Driver { .. }
            | Commands::Task { .. }
            | Commands::Config { .. }
            | Commands::Next { .. }
            | Commands::Status { .. }
            | Commands::Inbox { .. },
        ) => {
            return Err(anyhow::anyhow!(
                "this command is dispatched in `main` before the async runtime exists"
            ));
        }
        // Before `tui::init()`: a raw-mode terminal would corrupt a git hook's refusal output. The
        // re-entry arms judge their alias and FAIL CLOSED (exit 1, guard 2), naming the recovery
        // route.
        Some(Commands::Envelope { action }) => match action {
            EnvelopeAction::Scan { alias, root } => {
                // `Alias::new` also refuses look-alike shapes.
                let alias = match gsd_meta_manager::registry::Alias::new(&alias) {
                    Ok(alias) => alias,
                    Err(refusal) => {
                        eprintln!("Error: {refusal}");
                        eprintln!("No envelope sanctions a scan for it.");
                        std::process::exit(1);
                    }
                };
                let report = gsd_meta_manager::envelope::scan::scan_with_external(
                    &root,
                    gsd_meta_manager::envelope::scan::ScanLimits::default(),
                );
                // Safe to print: the report carries file, line and rule, and has nowhere to hold a
                // matched secret.
                println!(
                    "alias={} root={}",
                    render_for_terminal(alias.as_str()),
                    render_for_terminal(&root.display().to_string())
                );
                print!("{}", report.render());
                // The exit code IS the control (D-25): a finding exits non-zero.
                std::process::exit(if report.is_clean() { 0 } else { 1 });
            }
        },
        None => {
            // The first frame is drawn from `config.json` alone; project reads run off this thread
            // (`gsd_meta_manager::startup`). `App::new` runs before `tui::init()` so a refusal
            // exits before terminal setup.
            let mut app = App::new(config_path)?;
            // What the user asked to be written gets written, whichever way this ends.
            let writes = app.ctx.background.writes();
            let _writes_done = writes.wait_on_drop();
            tui::wait_before_exit(writes);
            let launch_alias = match cli.target.as_deref() {
                None => None,
                Some(target) => {
                    let cwd = match std::env::current_dir() {
                        Ok(cwd) => cwd,
                        Err(err) => {
                            eprintln!("Error: cannot resolve the current directory: {err}");
                            std::process::exit(1);
                        }
                    };
                    match app.resolve_launch(target, &cwd)? {
                        Ok(alias) => Some(alias),
                        Err(err) => {
                            // `Display` escapes the target and path.
                            eprintln!("Error: {err}");
                            eprintln!("{}", err.suggestion(&app.ctx.config));
                            std::process::exit(1);
                        }
                    }
                }
            };
            let launch_alias = launch_alias.as_deref();

            // Before the view opens: without a channel a job it asks for would run on
            // this thread, in front of the first frame.
            let event_bus = EventBus::new();
            app.ctx.event_tx = Some(event_bus.tx.clone());
            app.prepare_first_frame(launch_alias);

            let mut terminal = tui::init()?;
            if let Err(e) = terminal.draw(|frame| gsd_meta_manager::ui::render(frame, &mut app)) {
                let _ = tui::restore();
                // Dropping it would print on a terminal that may be gone.
                std::mem::forget(terminal);
                return Err(e.into());
            }

            let input = match event_bus.spawn_input_reader() {
                Ok(r) => r,
                Err(e) => {
                    let _ = tui::restore();
                    return Err(e.into());
                }
            };
            // The 250 ms tick drives the session poll and status expiry and wakes an idle loop;
            // removing it silently breaks session detection.
            event_bus.spawn_tick(250);
            #[cfg(unix)]
            event_bus.spawn_hang_up_listener();
            #[cfg(unix)]
            event_bus.spawn_terminate_listener();

            app.start_loader(launch_alias);
            app.start_housekeeping();

            let mut sources = event_bus.into_sources();

            let result = run_tui_loop(&mut terminal, &mut app, &mut sources, &input).await;
            // A landing that has started is waited for, and that can take long.
            let stopping = app.stop_oneoff_work();
            #[cfg(unix)]
            tui::stop_creations_when_interrupted();

            let lost = match &result {
                Ok(LoopEnd::Quit) => {
                    if let Err(e) = tui::restore() {
                        tracing::warn!("could not restore the terminal: {e}");
                    }
                    None
                }
                Ok(LoopEnd::TerminalLost(reason)) => {
                    // A SIGHUP sent by hand leaves the terminal alive.
                    if !gsd_meta_manager::input::terminal_is_gone() {
                        let _ = tui::restore();
                    }
                    Some(reason.clone())
                }
                // A failed draw means a lost terminal if the terminal cannot be
                // restored either.
                Err(e) => tui::restore().err().map(|_| e.to_string()),
            };
            // Dropping it would only show the cursor, which `restore` did, and print
            // when that fails.
            std::mem::forget(terminal);
            if lost.is_none() {
                if stopping {
                    err_line(
                        "Waiting for the running merge to stop or finish... (Ctrl-C to leave now)",
                    );
                }
                let running = || app.stop_oneoff_work();
                answers_of_landings(&mut sources.actions, running, err_line).await;
            }
            if let Some(reason) = &lost {
                tui::limit_exit();
                tracing::warn!("the terminal went away, ending: {reason}");
            }
            if lost.is_none() {
                result?;
            }
        }
    }

    Ok(())
}

enum LoopEnd {
    Quit,
    /// The terminal is gone, for the reason given. A normal end: exit code 0.
    TerminalLost(String),
}

/// The logic is in `gsd_meta_manager::main_loop::pump`, in the library, so `cargo test --lib` can
/// reach it.
async fn run_tui_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    sources: &mut Sources,
    input: &gsd_meta_manager::input::InputReader,
) -> anyhow::Result<LoopEnd> {
    loop {
        // The first mouse-capture enable, after every fallible startup `?`; every exit is followed
        // by `tui::restore()`.
        if app.mouse_capture != tui::mouse_captured() {
            if let Err(e) = tui::set_mouse_capture(app.mouse_capture) {
                app.mouse_capture = tui::mouse_captured();
                app.ctx.status_message = Some((
                    format!("Mouse capture unavailable: {e}"),
                    std::time::Instant::now(),
                ));
                app.needs_redraw = true;
            }
        }

        if app.ctx.needs_redraw {
            app.needs_redraw = true;
            app.ctx.needs_redraw = false;
        }

        if app.needs_redraw {
            let started = std::time::Instant::now();
            terminal.draw(|frame| gsd_meta_manager::ui::render(frame, app))?;
            warn_if_slow(
                &format!("draw of {}", app.top_screen_name()),
                started.elapsed(),
            );
            app.needs_redraw = false;
        }

        // Written after the frame, never from `render` or a key handler, so it cannot land inside
        // ratatui's output.
        if let Some(sequence) = app.pending_osc52.take() {
            use std::io::Write;
            let mut out = std::io::stdout();
            if let Err(e) = out
                .write_all(sequence.as_bytes())
                .and_then(|()| out.flush())
            {
                tracing::warn!("OSC 52 write failed: {e}");
            }
        }

        match pump(app, sources, &std::time::Instant::now).await {
            PumpOutcome::Action | PumpOutcome::RedrawTick => {}
            PumpOutcome::TerminalLost(reason) => return Ok(LoopEnd::TerminalLost(reason)),
            // The channels are closed: continuing would spin.
            PumpOutcome::Idle => {
                tracing::warn!("event loop: all message sources closed, exiting");
                break;
            }
        }

        if let Some((path, line)) = app.pending_editor.take() {
            // Determine editor: $VISUAL > $EDITOR > vi
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| "vi".to_string());

            // `code -w` runs through `sh`, with the path always a separate argument.
            let (program, argv) = gsd_meta_manager::app::editor_command(&editor, &path, line);

            // The input reader is parked first, so it cannot race the editor for keys; mouse
            // capture comes back only if it was on.
            let mut handoff = tui::Handoff::new(terminal);
            let status = run_with_terminal_suspended(input, &mut handoff, || {
                std::process::Command::new(&program).args(&argv).status()
            });
            let lost = handoff.lost;

            // `App::after_editor` applies (or keeps) a DIRECTION.md edit temp.
            let exit = match status {
                Ok(s) if s.success() => {
                    app.ctx.status_message = Some((
                        format!(
                            "Editor closed: {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ),
                        std::time::Instant::now(),
                    ));
                    gsd_meta_manager::app::EditorExit::Success
                }
                Ok(s) => {
                    app.ctx.status_message = Some((
                        format!("Editor exited with: {}", s),
                        std::time::Instant::now(),
                    ));
                    gsd_meta_manager::app::EditorExit::Failed(s.to_string())
                }
                Err(e) => {
                    app.ctx.status_message = Some((
                        format!("Failed to launch {}: {}", editor, e),
                        std::time::Instant::now(),
                    ));
                    gsd_meta_manager::app::EditorExit::SpawnError(format!("{editor}: {e}"))
                }
            };

            app.after_editor(&path, exit);

            if let Some(e) = lost {
                return Ok(LoopEnd::TerminalLost(e.to_string()));
            }
            app.needs_redraw = true;
        }

        if app.should_quit {
            break;
        }
    }

    Ok(LoopEnd::Quit)
}

#[cfg(test)]
mod tests {
    use super::{log_filter, DEFAULT_LOG_FILTER};

    #[test]
    fn rust_log_wins_over_the_default_filter() {
        assert_eq!(log_filter(None), DEFAULT_LOG_FILTER);
        assert_eq!(log_filter(Some(" ".into())), DEFAULT_LOG_FILTER);
        assert_eq!(log_filter(Some("off".into())), "off");
    }
}
