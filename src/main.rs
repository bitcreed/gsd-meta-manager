mod cli_targets;
mod driver_cli;
mod driverctl_cli;
mod event;
mod inbox_cli;
mod next_cli;
mod status_cli;
mod task_cli;
mod taskctl_cli;
mod tui;

/// The agent skill `--skill` prints (quick 261110-qap). Under `src/`, so Cargo.toml's
/// anchored `exclude` keeps it in the packaged crate.
const AGENT_SKILL: &str = include_str!("agent_skill.md");

use cli_targets::{canon_or_raw, err_line, out_line};
use event::EventBus;
use gsd_meta_manager::app::App;
use gsd_meta_manager::cli::{Cli, Commands, EnvelopeAction};
use gsd_meta_manager::config::{load_config, save_config, Config};
use gsd_meta_manager::input::run_with_terminal_suspended;
use gsd_meta_manager::launch_target::shell_word;
use gsd_meta_manager::main_loop::{pump, warn_if_slow, PumpOutcome, Sources};
use gsd_meta_manager::registry::{add_project, list_projects, remove_project};
use gsd_meta_manager::text::render_for_terminal;

/// What is logged when `RUST_LOG` does not say: this app's warnings and every error.
///
/// It used to be errors only, so the log stayed empty through every freeze, watcher
/// failure and slow update the app warned about.
const DEFAULT_LOG_FILTER: &str = "error,gsd_meta_manager=warn";

/// `RUST_LOG` when it is set to something, else [`DEFAULT_LOG_FILTER`].
fn log_filter(rust_log: Option<String>) -> String {
    rust_log
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_LOG_FILTER.to_string())
}

/// Install the file-logging subscriber, or install nothing.
///
/// **Fallible on purpose (D-25, T-27-11).** This used to be
/// `tracing_appender::rolling::daily`, which PANICS (rc 101) when the log
/// directory cannot be created. Under an unwritable data dir that turned every
/// invocation of the binary into a crash, and an in-sandbox `driverctl hook`
/// that crashes is a PreToolUse gate that fails open. The builder returns a
/// `Result`; on `Err` no subscriber is installed and the `tracing` macros become
/// no-ops, so logging is lost and nothing else is. The TUI still starts; a
/// missing log file is a smaller harm than a refused launch.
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

/// A synchronous entry point, so `driverctl` runs before anything that can fail
/// in the environment it is spawned into (D-25).
///
/// `driverctl log|show|hook` is re-entered by the sandboxed driver and by the
/// Claude hooks, where the data dir may be unwritable and no tokio runtime is
/// needed. It is therefore dispatched here, FIRST: before tracing init,
/// `color_eyre::install`, config loading and the runtime. The exit code is the
/// control, so `driverctl_cli::run` returns it and this function exits with it.
fn main() -> anyhow::Result<()> {
    let mut cli = Cli::parse_checked();
    // `--skill` is read-only like `next`: before `init_tracing`, so it writes no log
    // file. A closed pipe is ignored.
    if cli.skill {
        let _ = std::io::Write::write_all(&mut std::io::stdout().lock(), AGENT_SKILL.as_bytes());
        std::process::exit(0);
    }
    match cli.command.take() {
        Some(Commands::Driverctl { action }) => std::process::exit(driverctl_cli::run(action)),
        // The one-off agent's report CLI (quick 261103-f5y): before `init_tracing`
        // for the reason `driverctl` is, it runs inside the sandbox and must create
        // no log file.
        Some(Commands::Taskctl { action }) => std::process::exit(taskctl_cli::run(action)),
        // The in-sandbox bridge (28.1-05, D-08): before `init_tracing` for the
        // same reason as `driverctl`, it creates no file and writes no stdout.
        // Its exit code is the driver's, handed back to bwrap.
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
        // `next` is the read-only router hint (Phase 29, D-21): dispatched here,
        // before `init_tracing`, because tracing creates a log file and `next`
        // must write nothing, in or out of the sandbox.
        Some(Commands::Next {
            project,
            target_phase,
            ..
        }) => std::process::exit(next_cli::run(
            &project,
            target_phase.as_deref(),
            cli.config.clone(),
        )),
        // `status` is the read-only query for scripts and agents (quick 261110-qap):
        // before `init_tracing` for the same reason as `next`, it writes no log file.
        Some(Commands::Status { projects, .. }) => {
            std::process::exit(status_cli::run(&projects, cli.config.clone()))
        }
        // `inbox` is the read-only owner query (Phase 34, D-18): before `init_tracing`
        // for the same reason as `status`, it writes no log file.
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

    // Initialize tracing subscriber with file appender before anything else
    init_tracing();

    // `driver` is synchronous too (the launcher is std threads, never an `async
    // fn`), so it runs here, after tracing is up and before the runtime exists.
    // Its exit code is the control.
    match cli.command.take() {
        Some(Commands::Driver { action }) => {
            std::process::exit(driver_cli::run(action, cli.config.clone()))
        }
        // `task` (quick 261103-f5y) is the one-off launcher's command line:
        // synchronous for the reason `driver` is.
        Some(Commands::Task { action }) => {
            std::process::exit(task_cli::run(action, cli.config.clone()))
        }
        other => cli.command = other,
    }

    color_eyre::install().map_err(|e| anyhow::anyhow!("{}", e))?;

    // Built explicitly, with every driver enabled and the multi-thread flavour,
    // so the runtime is exactly what `#[tokio::main]` used to build.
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
            // The argv-to-identity conversion, before any function that could
            // create or answer for an identity runs (D-17-2). A derived alias
            // goes through the same judgment as a typed one, which is why the
            // hint names the explicit-alias form.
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
            // Pruning loader: stale git-worktree entries are removed (and the
            // config saved once) before the new entry is judged (quick 260925-x0v).
            let (config, _pruned) =
                gsd_meta_manager::registry::load_config_pruning_worktrees(&config_path)?;
            // The membership check keeps the RAW bytes (`as_str`) — it is a
            // lookup into `config.projects` and an escaped key would miss every
            // entry. The sentence beneath it is READ, so it carries the escaped
            // form. Same value, one line apart, two different answers; that is
            // the whole split the withdrawn `Display` impl forces you to make.
            if let Some(existing) = config.projects.get(alias.as_str()) {
                // `render_for_terminal`, not `display_identity`: ONE composition
                // for every CLI echo, so no site decides for itself which half
                // of the class applies (WR-01, `21-24`). This particular value
                // has already passed `Alias::new`, so the finite identity
                // alphabet means neither class can be present and the call is a
                // no-op today — it is here so the answer does not depend on
                // that remaining true, and so `grep display_identity src/main.rs`
                // has nothing to find.
                let shown = render_for_terminal(alias.as_str());
                err_line(&if canon_or_raw(&existing.path) == canonical_path {
                    format!("Error: this project is already registered as '{shown}'")
                } else {
                    format!(
                        "Error: alias '{shown}' already exists. Provide an explicit alias: \
                         gsd-meta-manager add {path_word} <alias>"
                    )
                });
                std::process::exit(1);
            }
            let mut config = config;
            // RAW into `add_project`: that is the value becoming the key.
            if let Err(e) = add_project(&mut config, &alias, &canonical_path) {
                // A linked worktree is refused with the main worktree to add
                // instead (quick 260925-x0v). Both paths come from the
                // filesystem, so both are escaped before reaching the terminal.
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
            // READ by a human, so escaped. A confirmation that renders a name
            // other than the one just written is a confirmation of the wrong
            // thing.
            // Same composition, same reason as the duplicate-alias echo above:
            // this value passed `Alias::new` so both classes are already
            // impossible, and the call is here so that fact is not what the
            // display honesty depends on.
            out_line(&format!(
                "Added project '{}' at {shown_path}",
                render_for_terminal(alias.as_str())
            ));
        }
        // **The ONE deliberately-raw alias consumer (D-17-3), recorded loudly
        // rather than left to be discovered as an oversight.** Removal is a
        // membership-checked lookup that CREATES NOTHING, and it is the recovery
        // path for exactly the entries this build's registration refusals
        // orphan: pass 6 measured that an older build did register invisible and
        // look-alike aliases, and those rows are still in `config.json` and
        // still rendered by `list`. A removal that could not name what an older
        // build registered would make a bad entry permanent — itself a
        // WR-06-class falsehood generator ("Project not found" about an entry
        // `list` prints). Classified `raw-by-design` in guard ten's table with
        // this reason.
        //
        // **Accepting and echoing are now separated STRUCTURALLY rather than
        // remembered** (21-21, T-21-21-03). The argv string is bound into
        // `registry::LegacyRegistryKey`, which judges nothing — removal still
        // accepts byte-for-byte what an older build registered, which is
        // D-17-3's whole content — but which implements no `Display` and no
        // conversion into a string-like type. So `remove_project` keeps getting
        // the raw bytes while the echo below CANNOT be written unescaped without
        // a deliberate, visible choice. Before this, the arm bound a bare
        // `String` and the echo printed a raw legacy alias; verification pass 8
        // measured a bidi spoof through that line.
        Some(Commands::Remove { alias }) => {
            let key = gsd_meta_manager::registry::LegacyRegistryKey::from_argv(alias);
            let mut config = load_config(&config_path)?;
            // The key goes in WHOLE, since `21-24` (CR-01). It used to be
            // unwrapped here — `remove_project(&mut config,
            // key.as_raw_for_lookup_only())` — which handed the function a bare
            // `&str` and let its own failure path write `bail!("Project not
            // found: {}", alias)` one line above this echo. So `remove`'s
            // SUCCESS echo had been made to ask whether to escape and its
            // FAILURE echo, one line up, had never been asked. The lookup is
            // still on the RAW bytes; it now happens inside `remove_project`,
            // where the type is what makes the raw `bail!` unwritable.
            if let Err(e) = remove_project(&mut config, &key) {
                err_line(&format!(
                    "Error: {e} (registered aliases: gsd-meta-manager list)"
                ));
                std::process::exit(1);
            }
            save_config(&config, &config_path)?;
            // ESCAPED — this is read by a person. `escaped_for_display` now
            // delegates to `Untrusted::shown`, i.e. `text::render_for_terminal`:
            // BOTH the invisible-formatting class and the ESC/C0/DEL/C1 control
            // class. Before `21-24` it applied only the first, and a legacy key
            // carrying `\u{1b}[31m` printed a live ANSI colour sequence through
            // this very line — measured at the built binary (WR-01).
            //
            // That the raw route is not merely discouraged but IMPOSSIBLE is
            // certified by a control that can FAIL, not by this comment:
            // `text::tests::an_untrusted_carrier_implements_none_of_the_string_conversions`
            // asserts the absent conversions at runtime and was observed red by
            // planting them. The verbatim compile error for the raw `bail!` is
            // quoted where it belongs — in `registry::remove_project`'s own doc,
            // beside the signature that produces it.
            out_line(&format!("Removed project '{}'", key.escaped_for_display()));
        }
        Some(Commands::List) => {
            // Pruning loader (quick 260925-x0v); `remove` deliberately keeps
            // plain `load_config` so `remove agent-…` still finds its entry
            // [inferred].
            let (config, _pruned) =
                gsd_meta_manager::registry::load_config_pruning_worktrees(&config_path)?;
            let projects = list_projects(&config);
            if projects.is_empty() {
                out_line("No projects registered. Add one: gsd-meta-manager add <path>");
            } else {
                out_line(&format!("{:<20} {:<50} ADDED", "ALIAS", "PATH"));
                out_line(&"-".repeat(90));
                for (alias, project) in projects {
                    // **Escaped, not raw** (D-19-5). New registrations cannot
                    // carry invisible bytes, but rows an older build accepted
                    // are still here — and pass 7 measured this exact loop
                    // printing a legacy `gsd-\u{202e}nur` as `gsd-run`. Trojan
                    // Source (CVE-2021-42574) in the tool's own project list.
                    // This is the ONE site in this file that reads raw
                    // `config.projects` keys rather than an `Alias`, so it is
                    // the one where legacy rows actually arrive.
                    //
                    // **BOTH classes, since `21-24` (WR-01).** This used to be
                    // `display_identity` alone, which answers only
                    // `General_Category=Cf` union `Default_Ignorable_Code_Point`.
                    // `ESC` is `Cc` and in NEITHER of those, so the other half
                    // of the class walked straight through: measured at the
                    // built binary, a legacy key `ev\u{1b}[31mil` printed
                    // `ev^[[31mil` here — a live ANSI colour sequence the
                    // terminal honours, from a row on disk. The tree already
                    // said so at `ui/screens/driver.rs:874-878`:
                    //
                    //   "Neither subsumes the other, and this is the only place
                    //    a registry key is drawn on this path."
                    //
                    // What was missing was a single place that COMPOSED them.
                    // `text::render_for_terminal` is that place, so this loop no
                    // longer decides the question for itself. It is the class
                    // WITHOUT the `DRIVER_OUTPUT_LINE_CELLS` cap on purpose:
                    // `sanitize_render_line` would silently truncate a long
                    // alias at 512 characters and append an ellipsis, which is a
                    // display cap for agent prose, not for a project name.
                    //
                    // The `{:<20}` below is honoured because `Rendered`'s
                    // `Display` uses `f.pad(&self.0)`, not `write_str` —
                    // `write_str` ignores the formatter's width and fill, so
                    // this table silently lost its columns (`clean /tmp` where
                    // it had printed `clean                /tmp`). 21-24 found
                    // that by binary measurement and worked around it here with
                    // a `.to_string()`, because `src/text.rs` was outside its
                    // plan's diff; commit `7bf8f6b` fixed it at the source and
                    // added `rendered_display_honours_the_format_spec_in_both_directions`
                    // to certify it, so the workaround is gone and the padding
                    // is now the type's own behaviour.
                    out_line(&format!(
                        "{:<20} {:<50} {}",
                        render_for_terminal(alias),
                        render_for_terminal(&project.path.display().to_string()),
                        project.added
                    ));
                }
            }
        }
        // This arm is BEFORE `tui::init()` by construction, and the position is
        // doing real work. A git hook's stdout and stderr belong to the pushing
        // git process; a terminal put into raw mode by ratatui on the way past
        // would corrupt the very output that carries the refusal.
        //
        // **The envelope re-entry arms judge their alias and FAIL CLOSED**
        // (D-17-2, T-21-17-07). The generated hook stubs pass the alias they
        // were installed with; a stub installed by an older build can carry a
        // value this build no longer admits, and the honest answer to "I cannot
        // tell which project this names" is each arm's existing refusal exit
        // code — 1 for the hooks and askpass, 2 for the guard — never a pass.
        // Each refusal NAMES THE RECOVERY ROUTE, because the first user to meet
        // this meets it as `exit 1` on `git push`, and a refusal a user cannot
        // act on is a bug report rather than an error message.
        // Never reached: `main` dispatches `driverctl` before this runtime
        // exists (D-25). The arm exists so the match stays exhaustive, and it
        // returns an error rather than panicking.
        Some(Commands::Driverctl { .. }) => {
            return Err(anyhow::anyhow!(
                "driverctl is dispatched in `main` before the async runtime exists"
            ));
        }
        // Never reached: `main` dispatches `taskctl` before tracing and this
        // runtime exist (quick 261103-f5y).
        Some(Commands::Taskctl { .. }) => {
            return Err(anyhow::anyhow!(
                "taskctl is dispatched in `main` before the async runtime exists"
            ));
        }
        // Never reached: `main` dispatches `bridge` before tracing and this
        // runtime exist (28.1-05).
        Some(Commands::Bridge { .. }) => {
            return Err(anyhow::anyhow!(
                "bridge is dispatched in `main` before the async runtime exists"
            ));
        }
        // Never reached either: `main` runs `driver` synchronously, before this
        // runtime exists, so the launcher never lives inside an `async fn`.
        Some(Commands::Driver { .. }) => {
            return Err(anyhow::anyhow!(
                "driver is dispatched in `main` before the async runtime exists"
            ));
        }
        // Never reached: `main` runs `task` synchronously, like `driver`.
        Some(Commands::Task { .. }) => {
            return Err(anyhow::anyhow!(
                "task is dispatched in `main` before the async runtime exists"
            ));
        }
        // And `next`, which runs even earlier (before tracing) so it can write nothing.
        Some(Commands::Next { .. }) => {
            return Err(anyhow::anyhow!(
                "next is dispatched in `main` before tracing and the async runtime exist"
            ));
        }
        // And `status`, dispatched at the same early point as `next`.
        Some(Commands::Status { .. }) => {
            return Err(anyhow::anyhow!(
                "status is dispatched in `main` before tracing and the async runtime exist"
            ));
        }
        // And `inbox`, dispatched at the same early point as `status`.
        Some(Commands::Inbox { .. }) => {
            return Err(anyhow::anyhow!(
                "inbox is dispatched in `main` before tracing and the async runtime exist"
            ));
        }
        Some(Commands::Envelope { action }) => match action {
            EnvelopeAction::Scan { alias, root } => {
                // Was a manual `is_plain_path_component` check — a fifth site
                // spelling the alias judgment for itself. `Alias::new` is that
                // judgment, and it also refuses the look-alike shapes the bare
                // predicate accepted before D-17-1.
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
                // Stdout, because this entry point is read by a human. The
                // report is safe to print by construction: it carries file,
                // line and rule, and has nowhere to hold a matched secret.
                // READ by a human — this entry point prints to stdout for a
                // person, as the comment above says — so the alias is escaped.
                // The scan itself was handed `&root`, not this string.
                // One composition for every CLI echo (WR-01, `21-24`). Like the
                // `add` arm's two sites, this value passed `Alias::new`, so both
                // classes are already impossible and the call is a no-op today.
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
            // TUI mode
            //
            // The order below is the point (quick 261222-ih3): the first frame is
            // drawn from `config.json` alone, and everything that reads a project,
            // walks a directory tree or runs a program starts after it, off this
            // thread. The steps are in `gsd_meta_manager::startup`.
            //
            // `App::new` runs BEFORE `tui::init()` (quick 260930-vvk): the
            // launch target is resolved against the loaded registry and a
            // refusal must exit before any terminal setup (D-03). As a side
            // effect, a config-load error no longer leaves the terminal in raw
            // mode on the alternate screen.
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
                            // `Display` escapes the target and path (D-21-3).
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
            // Keep the 250ms tick. It drives the 20-tick session poll and the
            // 3s status-message expiry; `pump`'s 16ms redraw interval is a
            // separate concern and purely additive. Removing this would
            // silently break session detection.
            event_bus.spawn_tick(250);
            #[cfg(unix)]
            event_bus.spawn_hang_up_listener();

            app.start_loader(launch_alias);
            app.start_housekeeping();

            let mut sources = event_bus.into_sources();

            let result = run_tui_loop(&mut terminal, &mut app, &mut sources, &input).await;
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

/// Why the event loop ended.
enum LoopEnd {
    Quit,
    /// The terminal is gone, for the reason given. A normal end: exit code 0.
    TerminalLost(String),
}

/// Draw, [`pump`], the editor shell-out (through `input`, which is parked while
/// the editor owns the terminal), the quit check.
///
/// Everything that used to be a bare `rx.recv().await` here now lives in
/// `gsd_meta_manager::main_loop::pump`, in the **library**, because this file is
/// the binary and nothing in it is reachable from a `cargo test --lib` target.
/// That placement is what makes TRANS-03 testable at all.
async fn run_tui_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    sources: &mut Sources,
    input: &gsd_meta_manager::input::InputReader,
) -> anyhow::Result<LoopEnd> {
    loop {
        // Apply the desired mouse capture (quick 260926-dyf, I-14). This is
        // also the session's FIRST enable: it runs after every fallible startup
        // `?` in main's TUI arm, and every exit from this function is followed
        // by `tui::restore()`, which turns capture off.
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

        // Sync needs_redraw from ctx (screens set ctx.needs_redraw)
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

        // 37-07 D-09: an OSC 52 clipboard request is written after the frame, never
        // from `render` or a key handler, so it cannot land inside ratatui's output.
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
            // Every arm disabled: the channels are closed, so no further
            // message can ever arrive and continuing would spin. Unreachable
            // while the redraw timer arm exists, but breaking is the only
            // non-spinning response if that ever changes.
            PumpOutcome::Idle => {
                tracing::warn!("event loop: all message sources closed, exiting");
                break;
            }
        }

        // Check if a screen action requested an editor launch
        if let Some((path, line)) = app.pending_editor.take() {
            // Determine editor: $VISUAL > $EDITOR > vi
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| "vi".to_string());

            // The library decides the program and argv (WR-06: `code -w` runs
            // through `sh`, the path always a separate argument); this is the one
            // place the process is built.
            let (program, argv) = gsd_meta_manager::app::editor_command(&editor, &path, line);

            // Suspend the TUI. D-05: mouse capture goes off before the terminal
            // is handed to the editor (`Handoff::release_terminal` -> `restore`),
            // and comes back on return only if it was on. The input reader is
            // parked first, so it cannot race the editor for keystrokes
            // (quick 261103-tn4).
            let mut handoff = tui::Handoff::new(terminal);
            let status = run_with_terminal_suspended(input, &mut handoff, || {
                std::process::Command::new(&program).args(&argv).status()
            });
            let lost = handoff.lost;

            // The exit status also reaches the library: a DIRECTION.md edit temp is
            // applied (or kept, on a failed editor) by `App::after_editor`, not here.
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

            // The edit may have changed the file the browser is showing; a known edit
            // temp is applied.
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
