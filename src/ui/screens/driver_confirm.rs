//! **The driver confirmation** — the one `[y/n]` popup behind the Driver tab's
//! two confirmed actions: toggling a project's driver opt-in record (`o`) and
//! killing a launcher run (`x`).
//!
//! Phase 31 (D-03) retired the legacy `drive` start and stop actions and the
//! dashboard keys that pushed this screen, so [`DriverAction`] is exactly
//! `ToggleOptIn` and `StopLauncher`. The shape is the one Phase 17 set: modelled
//! file for file on [`super::delete_confirm`] — the same `[y/n]` footer, the same
//! `Color::Red` for a direction that takes something away, the same free
//! functions doing the work and reporting through `ctx.error_message` /
//! `ctx.status_message`, and the same `ScreenAction::Pop` on both arms.
//!
//! **What the opt-in record does now.** The launcher's push step reads its PR caps
//! from it (`launcher::push::policy_for`) and falls back to the defaults when
//! there is none. A configured `branch_namespace` is kept in the config but not
//! consulted: every run pushes to its own `refs/heads/gsd-auto/<alias>/<run-id>`
//! (`launcher::push::dest_ref`). The prompts say the PR caps and nothing more: no
//! safety claim the code does not back (T-17-48, WR-02).
//!
//! Driver state is read from the **sibling maps on `AppContext`** — never from
//! `ProjectState`, whose derived `PartialEq` drives the v1.4 unchanged-state
//! status suppression that a multi-hour run would otherwise defeat for its whole
//! duration (D-25, ARCHITECTURE AP1).

use super::confirm_popup::{ConfirmOutcome, ConfirmPopup};
use super::{AppContext, Screen, ScreenAction};
use crate::action::Action;
use crate::background::Job;
use crate::config::DriverOptIn;
use crate::registry;
use crate::ui::mouse::MouseInput;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

/// Which of the two driver actions this confirmation is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverAction {
    /// Toggle the driver opt-in record for the selected project.
    ToggleOptIn,
    /// Stop a launcher run (28-07, D-11). The run id lives on the screen so this
    /// enum stays `Copy`.
    StopLauncher,
}

/// One confirmation screen serving both driver actions.
pub struct DriverConfirmScreen {
    alias: String,
    action: DriverAction,
    /// The launcher run a [`DriverAction::StopLauncher`] will stop; empty for the
    /// opt-in toggle. One field feeds both the prompt and the dispatch, so a
    /// confirmation that named one run while stopping another is not expressible
    /// (T-18-41, T-28-18).
    run_id: String,
    popup: ConfirmPopup,
}

impl DriverConfirmScreen {
    /// A confirmation for `action` on `alias`, with no run attached.
    pub fn new(alias: String, action: DriverAction) -> Self {
        Self {
            alias,
            action,
            run_id: String::new(),
            popup: ConfirmPopup::default(),
        }
    }

    /// A confirmation for stopping launcher run `run_id` of `alias` (28-07, D-11).
    pub fn new_launcher_stop(alias: String, run_id: String) -> Self {
        Self {
            run_id,
            ..Self::new(alias, DriverAction::StopLauncher)
        }
    }
}

/// The prompt for one action, stating the **consequence** rather than the
/// mechanism, and naming the alias.
///
/// `record` is the project's opt-in record *right now*, which is what decides
/// the direction of a toggle. Free function rather than a method so the whole
/// prompt matrix is testable without constructing a screen.
///
/// **Both opt-in directions say only what the record feeds** (C12, T-17-48,
/// WR-02): the push step reads its PR caps from it (`launcher::push::policy_for`)
/// and uses the defaults without one. A configured namespace is accepted
/// and validated but not consulted (every run pushes to its own
/// `refs/heads/gsd-auto/<alias>/<run-id>`, `launcher::push::dest_ref`), so the
/// prompts do not mention one. Neither
/// claims a gate or says that a run can or cannot start, because nothing
/// here gates a run — and a safety claim the implementation does not back is
/// worse than no claim at all.
///
/// Withdrawing removes the whole record, and with it the PR caps a user wrote into
/// `config.json`; a later grant does not bring them back. When the record holds one,
/// the prompt says that they are deleted.
///
/// The alias is escaped through [`crate::text::render_for_terminal`]: this prompt
/// is the last thing a human reads before an irreversible act, and
/// `sanitize_render_line` answers a DIFFERENT question — it strips `ESC` and
/// C0/DEL, the *control* class, and says nothing about the invisible-formatting
/// class (`General_Category=Cf` union `Default_Ignorable_Code_Point`). The two
/// compose; neither replaces the other. Nothing dispatched changes:
/// `do_stop_launcher` and `do_toggle_opt_in` receive `&self.alias` raw.
fn prompt_text(
    alias: &str,
    action: DriverAction,
    record: Option<&DriverOptIn>,
    run_id: &str,
) -> String {
    // `render_for_terminal`, not a bare `display_identity` (21-28 T3, WR-05).
    // This was the one BARE invisible-class call left in either of this plan's
    // render files: it answered `Cf`/`Default_Ignorable` and said nothing about
    // `ESC`/C0/DEL, on the prompt a human reads immediately before an
    // irreversible act. `render_for_terminal` is the ONE composition of both
    // classes, so this stops being a site a reader has to check.
    //
    // Cross-plan contract: 21-29 lands a census in this same wave asserting
    // that no executable `display_identity` call under `src/ui/` stands outside
    // a composition. After the worktree merge it cannot edit this file, so this
    // conversion has to happen here.
    let alias = &crate::text::render_for_terminal(alias);
    match (action, record) {
        (DriverAction::StopLauncher, _) => {
            // The run id is a directory name and so third-party text: both classes
            // are escaped, through the one composition.
            let run_id = crate::text::render_for_terminal(run_id);
            format!(
                "Kill launcher run {run_id} on \"{alias}\"? Its whole sandbox scope is \
                 stopped now, mid-dispatch, and the in-flight work is not reported. To let \
                 the driver finish its current dispatch and end, use [c] then stop. [y/n]"
            )
        }
        (DriverAction::ToggleOptIn, Some(record)) => {
            let caps = if record.pr_cap_per_24h.is_some() || record.pr_cap_per_run.is_some() {
                "The PR caps set in config.json are deleted"
            } else {
                "Its PR caps stop applying"
            };
            format!(
                "Withdraw the driver opt-in for \"{alias}\"? {caps}; the push step falls \
                 back to the defaults. [y/n]"
            )
        }
        (DriverAction::ToggleOptIn, None) => format!(
            "Record a driver opt-in for \"{alias}\"? The push step reads its PR caps from it; \
             without one it uses the defaults. [y/n]"
        ),
    }
}

/// `Color::Red` for the two directions that take something away — killing a
/// launcher run stops its whole sandbox scope, and withdrawing an opt-in removes
/// a record. The default foreground for granting one, following
/// `delete_confirm.rs`'s use of red for a destructive action.
fn prompt_color(action: DriverAction, opted_in: bool) -> Color {
    match action {
        DriverAction::StopLauncher => Color::Red,
        DriverAction::ToggleOptIn if opted_in => Color::Red,
        DriverAction::ToggleOptIn => Color::Reset,
    }
}

crate::ui::screens::adjudicate_screen!(
    DriverConfirmScreen,
    crate::ui::screens::RENDERS_ATTACKER_INFLUENCED_IDENTITY,
    "Draws the registry key into three prompts — kill launcher run, grant opt-in, \
     withdraw opt-in — each of which precedes an irreversible act, and draws the \
     launcher run id into the kill prompt. Nothing else is drawn: the recorded \
     prompt-input paths and digests are no longer shown. Fixture states: all \
     three prompts.",
);

impl Screen for DriverConfirmScreen {
    fn handle_key(
        &mut self,
        code: KeyCode,
        _modifiers: KeyModifiers,
        ctx: &mut AppContext,
    ) -> ScreenAction {
        match self.popup.on_key(code) {
            ConfirmOutcome::Confirm => {
                match self.action {
                    DriverAction::StopLauncher => do_stop_launcher(ctx, &self.alias, &self.run_id),
                    // The answer is a line on the screen this returns to.
                    DriverAction::ToggleOptIn => {
                        let _ = do_toggle_opt_in(ctx, &self.alias);
                    }
                }
                ScreenAction::Pop
            }
            ConfirmOutcome::Cancel => {
                ctx.needs_redraw = true;
                ScreenAction::Pop
            }
            ConfirmOutcome::Pending => {
                ctx.needs_redraw = true;
                ScreenAction::None
            }
        }
    }

    fn render(&self, frame: &mut Frame, area: Rect, ctx: &AppContext) {
        // Both actions are opened from the Driver tab, which stays rendered, dimmed,
        // behind the popup.
        super::detail::DetailScreen::new(self.alias.clone()).render_main_only(frame, area, ctx);
        super::confirm_popup::dim_background(frame, area);
        // The body is the consent prompt and nothing else (WR-01): Phase 31 deleted
        // the goal layer, so the file list, seam description and re-confirmation
        // promise the grant popup used to carry described controls that no longer
        // exist.
        let mut body: Vec<Line<'static>> = Vec::new();

        // The record comes from the config in memory, where the toggle reads its
        // direction too, so the prompt cannot describe one other than the one `y` will
        // take.
        let record = ctx
            .config
            .projects
            .get(&self.alias)
            .and_then(|entry| entry.driver_opt_in.as_ref());
        let opted_in = record.is_some();
        let prompt = prompt_text(&self.alias, self.action, record, &self.run_id);
        let color = prompt_color(self.action, opted_in);
        body.push(Line::from(Span::styled(
            super::confirm_popup::strip_key_hint(&prompt).to_string(),
            Style::default().fg(color),
        )));
        let (title, accent) = match self.action {
            DriverAction::StopLauncher => ("Kill driver run", Color::Red),
            DriverAction::ToggleOptIn if opted_in => ("Withdraw driver opt-in", Color::Red),
            DriverAction::ToggleOptIn => ("Record driver opt-in", Color::Yellow),
        };
        self.popup
            .record(super::confirm_popup::render_confirm_popup(
                frame,
                area,
                title,
                body,
                accent,
                self.popup.focus,
            ));
    }

    fn handle_mouse(&mut self, input: MouseInput, ctx: &mut AppContext) -> ScreenAction {
        super::confirm_popup::click_as_key(&self.popup, input).map_or(ScreenAction::None, |code| {
            self.handle_key(code, KeyModifiers::NONE, ctx)
        })
    }

    fn name(&self) -> &str {
        "driver_confirm"
    }
}

/// Ask the app to stop launcher run `run_id` of `alias` (28-07, D-11).
///
/// The message carries the run id: a launcher project can hold many runs, and
/// the id sent is the same `String` the prompt named (T-28-18).
/// `launcher::stop::stop_run` re-validates it against the project.
fn do_stop_launcher(ctx: &mut AppContext, alias: &str, run_id: &str) {
    dispatch(
        ctx,
        Action::LauncherStopRequested {
            alias: alias.to_string(),
            run_id: run_id.to_string(),
        },
        alias,
    );
}

/// Send one action, reporting visibly if there is nowhere to send it.
///
/// Without a channel there is no way to reach the app, and an action the user
/// asked for that quietly went nowhere is indistinguishable from a hang.
pub(super) fn dispatch(ctx: &mut AppContext, action: Action, alias: &str) {
    match &ctx.event_tx {
        Some(tx) => {
            let _ = tx.send(action);
        }
        None => {
            ctx.error_message = Some(format!(
                "Cannot reach the driver seam for \"{alias}\" — the event channel is closed"
            ));
        }
    }
    ctx.needs_redraw = true;
}

/// Flip the opt-in record for `alias` and persist it.
///
/// `registry::record_opt_in` and `registry::clear_opt_in` deliberately do not
/// persist, so this runs them through [`config::update_config`]: the toggle is
/// applied to a **fresh read** of `config.json`, and memory adopts only what
/// reached disk ([`AppContext::adopt_config`], quick 261125-kfc). The launcher's
/// push step reads `config.json` *from disk*, in a different process, so the
/// order is the point: the TUI never shows a record the push step cannot see.
///
/// **A failed save leaves memory exactly as it was, so no revert exists (WR-04).**
/// The old build changed memory first and put it back on a failed save, and the
/// withdrawal revert had to be an assignment of a clone of the record the user
/// granted, never a call to [`registry::record_opt_in`], which mints a record
/// with a fresh `opted_in_at` and a fresh digest snapshot (approving whatever the
/// disclosed files contain *now*, with no disclosure shown and no user act). With
/// nothing to revert nothing can launder: `record_opt_in` stays the sole
/// constructor of a record, so a `Some(record)` in a `config.json` is still proof
/// of a deliberate user act (D-14).
///
/// The direction is the one the user confirmed (read from memory before the
/// update). A grant is refused when the on-disk entry's path differs from the path
/// the user confirmed: the consent covers the files that were disclosed, and a
/// project another process repointed is a different set of files (D-14).
fn do_toggle_opt_in(ctx: &mut AppContext, alias: &str) -> ScreenAction {
    const TOGGLE: Job = Job::write("driver opt-in");
    let was_opted_in = registry::is_opted_in(&ctx.config, alias);
    // What the user confirmed: the path whose files the popup disclosed.
    let confirmed_path = ctx
        .config
        .projects
        .get(alias)
        .map(|entry| entry.path.clone());

    let alias = alias.to_string();
    let shown = alias.clone();
    ctx.update_registry(
        TOGGLE,
        move |config| {
            if was_opted_in {
                return registry::clear_opt_in(config, &alias);
            }
            if let (Some(entry), Some(confirmed)) = (config.projects.get(&alias), &confirmed_path) {
                if entry.path != *confirmed {
                    return Err(anyhow::anyhow!(
                        "\"{}\" changed on disk since you confirmed; nothing was recorded",
                        crate::text::render_for_terminal(&alias)
                    ));
                }
            }
            registry::record_opt_in(config, &alias)
        },
        move |ctx, ()| {
            let what = if was_opted_in {
                "withdrawn"
            } else {
                "recorded"
            };
            let message = format!("\"{shown}\": driver opt-in {what}");
            ctx.status_message = Some((message, std::time::Instant::now()));
            ScreenAction::None
        },
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::{Config, RegisteredProject};
    use std::path::Path;
    use tokio::sync::mpsc::UnboundedReceiver;

    pub(crate) const ALIAS: &str = "proj";

    /// An `AppContext` with one registered project, a live event channel, and a
    /// config path inside `root` with the registry saved there, so a registry
    /// write re-reads and rewrites a real file.
    ///
    /// `pub(crate)` so the sibling driver screens assert against the **same**
    /// `Action` receiver rather than each standing up its own full-field
    /// `AppContext` fixture.
    /// Every field of `AppContext` is named here, so this is one of the sites
    /// that breaks on any addition to it; concentrating that cost is the point.
    pub(crate) fn ctx_with_project(root: &Path) -> (AppContext, UnboundedReceiver<Action>) {
        use crate::change_tracker::ChangeTracker;
        use ratatui::widgets::TableState;
        use std::collections::HashMap;

        let mut config = Config::new();
        config.projects.insert(
            ALIAS.to_string(),
            RegisteredProject {
                path: root.to_path_buf(),
                added: "2026-07-29".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

        let ctx = AppContext {
            config,
            config_path: root.join("config.json"),
            project_states: HashMap::new(),
            table_state: TableState::default(),
            filtered_aliases: Vec::new(),
            filter_text: String::new(),
            change_tracker: ChangeTracker::new(),
            detail_sub_view_per_project: HashMap::new(),
            view_cache: HashMap::new(),
            status_message: None,
            error_message: None,
            event_tx: Some(tx),
            reparse_dispatches: 0,
            owner_digests: HashMap::new(),
            owner_digest_failed: Default::default(),
            owner_ack_busy: Default::default(),
            owner_copy_busy: false,
            inbox_view: Default::default(),
            settle_pending: Default::default(),
            agent_views: HashMap::new(),
            agents_scan_in_flight: false,
            sort_mode: crate::ui::screens::SortMode::default(),
            watcher: None,
            last_refresh: HashMap::new(),
            loads: Default::default(),
            detail_scroll_offset: 0,
            suggestion_index: 0,
            input_buffer: String::new(),
            needs_redraw: false,
            active_sessions: Vec::new(),
            session_locations: Default::default(),
            archive_cache: crate::archive::ArchiveCache::default(),
            // Fixtures default the experimental flag ON, so every driver test
            // written before 260917-fko keeps asserting what it always did;
            // the flag-off tests call `with_experimental(false)`.
            experimental: true,
            background: Default::default(),
        };
        // Memory mirrors disk, as in production: a toggle re-reads `config.json`.
        crate::config::save_config(&ctx.config, &ctx.config_path).expect("seed config.json");
        (ctx, rx)
    }

    /// A recorded prompt-input list for `granted_record`. The digests are
    /// recorded at opt-in but no popup draws them any more (WR-01).
    fn two_inputs() -> Vec<crate::config::PromptInput> {
        vec![
            crate::config::PromptInput {
                path: "CLAUDE.md".to_string(),
                digest: Some("sha256:aaaa".to_string()),
                extra: Default::default(),
            },
            crate::config::PromptInput {
                path: ".planning/STATE.md".to_string(),
                digest: Some("sha256:bbbb".to_string()),
                extra: Default::default(),
            },
        ]
    }

    #[test]
    fn the_toggle_records_and_then_clears_an_opt_in_record() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());

        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert!(
            registry::is_opted_in(&ctx.config, ALIAS),
            "the first toggle must record an opt-in"
        );
        assert!(ctx.error_message.is_none());

        // It persisted, which is what a different process (the push step) reads.
        let saved = crate::config::load_config(&ctx.config_path).expect("the toggle must save");
        assert!(
            saved.projects[ALIAS].driver_opt_in.is_some(),
            "an opt-in that never reached disk is invisible to the push step, which is \
             a different process and reads config.json"
        );

        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert!(
            !registry::is_opted_in(&ctx.config, ALIAS),
            "the second toggle must clear it"
        );
        let saved = crate::config::load_config(&ctx.config_path).expect("load");
        assert!(saved.projects[ALIAS].driver_opt_in.is_none());
    }

    // ========================================================================
    // A failed save reverts to what existed; it never approves (WR-04, SAFE-07)
    //
    // `registry::record_opt_in` is the ONLY function outside tests that
    // constructs a `DriverOptIn`, and that uniqueness is what makes a
    // `Some(record)` in a `config.json` proof of a deliberate user act (D-14).
    // Calling it on the withdrawal-direction revert broke exactly that: it
    // stamps a fresh `opted_in_at` and takes a fresh `current_prompt_inputs`
    // snapshot, so a project whose `CLAUDE.md` was rewritten under a `git pull`
    // — whose recorded digest would then no longer match (`PromptInputsDrifted`) —
    // came back with the NEW bytes already approved, with no disclosure shown
    // and no user act, and the next successful save persisted it.
    //
    // The equality assertions below are what proves the sole constructor is no
    // longer called on a revert: `record_opt_in` cannot reproduce a record it
    // did not write, because it re-stamps the timestamp even when nothing on
    // disk has moved.
    // ========================================================================

    /// A config path `update_config` cannot read, so it fails before any
    /// mutation runs and nothing is written.
    ///
    /// A **directory stands where `config.json` must be**, so reading it fails
    /// for every user. Deterministic and portable, and deliberately not a
    /// read-only directory: a permission bit does not stop a process running as
    /// root, which some CI does.
    fn unwritable_config_path(root: &Path) -> std::path::PathBuf {
        let path = root.join("blocked").join("config.json");
        std::fs::create_dir_all(&path).expect("a directory where the file must be");
        path
    }

    /// A record a user granted, at a moment and over a file set both
    /// distinguishable from anything `record_opt_in` would mint from a temp
    /// directory right now.
    ///
    /// That distinguishability is the whole assertion: an implementation that
    /// re-minted the record would differ in `opted_in_at` even if the disclosed
    /// files had not moved at all.
    fn granted_record() -> crate::config::DriverOptIn {
        crate::config::DriverOptIn {
            opted_in_at: "2020-01-01T00:00:00Z".to_string(),
            claude_md_digest: None,
            prompt_inputs: two_inputs(),
            extra: Default::default(),
            branch_namespace: None,
            credential: None,
            pr_cap_per_24h: None,
            pr_cap_per_run: None,
        }
    }

    /// Put `record` on the fixture project, as a prior opt-in the user granted.
    ///
    /// Persisted too, as a user's grant is, so the toggle's fresh read sees it. The
    /// result is ignored where the config path is unwritable on purpose.
    fn grant(ctx: &mut AppContext, record: crate::config::DriverOptIn) {
        ctx.config
            .projects
            .get_mut(ALIAS)
            .expect("the fixture project")
            .driver_opt_in = Some(record);
        let _ = crate::config::save_config(&ctx.config, &ctx.config_path);
    }

    /// Press `y` on the opt-in toggle, which is the only way a user reaches it.
    fn toggle(ctx: &mut AppContext) {
        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, ctx);
    }

    #[test]
    fn a_failed_save_after_a_withdrawal_restores_the_record_the_user_granted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        ctx.config_path = unwritable_config_path(dir.path());

        let granted = granted_record();
        grant(&mut ctx, granted.clone());

        toggle(&mut ctx);

        let after = ctx.config.projects[ALIAS]
            .driver_opt_in
            .clone()
            .expect("a withdrawal whose save failed must be rolled back in memory");
        assert_eq!(
            after, granted,
            "the revert must restore the record that EXISTED, field for field — \
             same opted_in_at, same prompt_inputs, same digests. Against the \
             unfixed build this fails on `opted_in_at` alone, because the revert \
             called `registry::record_opt_in`, which is a constructor rather than \
             a restore: it mints a new approval covering whatever the disclosed \
             files contain at that instant, with no disclosure shown and no user \
             act (WR-04)"
        );
    }

    #[test]
    fn a_failed_save_after_a_withdrawal_does_not_rebaseline_a_drifted_disclosure() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        ctx.config_path = unwritable_config_path(dir.path());

        // The drift the SHA-256 digests were added in plan 21-03 to catch: the
        // approval covers bytes that are no longer the bytes on disk.
        std::fs::write(
            dir.path().join("CLAUDE.md"),
            b"# rewritten under a git pull, after the user opted in\n",
        )
        .expect("the drifted file is written");

        let granted = granted_record();
        grant(&mut ctx, granted.clone());

        // Non-vacuity, asserted BEFORE the act rather than inferred after: the
        // recorded set and the on-disk set really do disagree, so "restored"
        // and "re-baselined" are distinguishable outcomes here.
        assert_ne!(
            granted.prompt_inputs,
            registry::current_prompt_inputs(dir.path()),
            "precondition: the recorded digests must differ from what the files \
             hash to now, or this test cannot tell a restore from a re-baseline"
        );

        toggle(&mut ctx);

        let after = ctx.config.projects[ALIAS]
            .driver_opt_in
            .clone()
            .expect("the withdrawal is rolled back");
        assert_eq!(
            after.prompt_inputs, granted.prompt_inputs,
            "the restored record must still carry the OLD digests, so a drift check \
             still refuses this project with PromptInputsDrifted. A revert \
             that re-snapshots the files launders exactly the drift the digests \
             exist to catch — and the next successful save persists the laundered \
             approval (T-21-10-02)"
        );
        assert_ne!(
            after.prompt_inputs,
            registry::current_prompt_inputs(dir.path()),
            "and it must not have adopted the new bytes"
        );
    }

    #[test]
    fn a_failed_save_after_a_grant_leaves_no_record_at_all() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        ctx.config_path = unwritable_config_path(dir.path());
        assert!(
            !registry::is_opted_in(&ctx.config, ALIAS),
            "precondition: the fixture starts NOT opted in"
        );

        toggle(&mut ctx);

        assert!(
            ctx.config.projects[ALIAS].driver_opt_in.is_none(),
            "`clear_opt_in` is the correct revert in this direction and is \
             unchanged: withdrawing a record that never reached disk needs no \
             prior value, and leaving one in memory would make the TUI report a \
             project as opted in while the push step — which reads config.json in a \
             different process — never sees the record"
        );
    }

    #[test]
    fn a_failed_save_names_the_save_failure_in_both_directions() {
        for (direction, prior) in [("withdrawal", Some(granted_record())), ("grant", None)] {
            let dir = tempfile::tempdir().expect("temp dir");
            let (mut ctx, _rx) = ctx_with_project(dir.path());
            ctx.config_path = unwritable_config_path(dir.path());
            if let Some(record) = prior {
                grant(&mut ctx, record);
            }

            toggle(&mut ctx);

            let message = ctx
                .error_message
                .as_deref()
                .unwrap_or_else(|| panic!("{direction}: the save failure must be visible"));
            assert!(
                message.starts_with("Failed to save config:"),
                "{direction}: the message must name the SAVE as what failed — it \
                 is the only thing the user can act on. Got: {message}"
            );
            assert!(
                !message.contains("could not be restored"),
                "{direction}: the in-memory registry WAS restored here, so the \
                 note must not appear. It is reserved for an alias that vanished \
                 from the config between the toggle and the revert, which no \
                 caller can currently produce — `record_opt_in` and \
                 `clear_opt_in` both bail on an unknown alias before the save is \
                 attempted. Got: {message}"
            );
            assert!(
                ctx.status_message.is_none(),
                "{direction}: a failed save must not also report success"
            );
        }
    }

    #[test]
    fn the_opt_in_toggle_keeps_an_entry_another_process_added() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut on_disk = crate::config::load_config(&ctx.config_path).expect("load");
        on_disk.projects.insert(
            "ext".to_string(),
            RegisteredProject {
                path: dir.path().join("ext"),
                added: "2026-02-02".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        crate::config::save_config(&on_disk, &ctx.config_path).expect("other writer");

        toggle(&mut ctx);

        let saved = crate::config::load_config(&ctx.config_path).expect("reload");
        assert!(
            saved.projects.contains_key("ext"),
            "the other writer's entry survives"
        );
        assert_eq!(saved.projects["ext"].added, "2026-02-02");
        assert!(saved.projects[ALIAS].driver_opt_in.is_some());
        assert!(registry::is_opted_in(&ctx.config, ALIAS));
        assert!(
            ctx.config.projects.contains_key("ext"),
            "memory adopted the file"
        );
        assert_eq!(ctx.error_message, None);
    }

    #[test]
    fn a_grant_is_refused_when_the_project_was_repointed_on_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        let mut on_disk = crate::config::load_config(&ctx.config_path).expect("load");
        on_disk.projects.get_mut(ALIAS).unwrap().path = dir.path().join("elsewhere");
        crate::config::save_config(&on_disk, &ctx.config_path).expect("other writer");
        let before = std::fs::read(&ctx.config_path).expect("read");

        toggle(&mut ctx);

        let message = ctx.error_message.as_deref().expect("the refusal is shown");
        assert!(message.contains("changed on disk"), "got: {message}");
        assert_eq!(std::fs::read(&ctx.config_path).expect("read"), before);
        assert!(
            !registry::is_opted_in(&ctx.config, ALIAS),
            "nothing was recorded in memory either"
        );
        assert!(ctx.status_message.is_none());
    }

    /// A launcher run id for the 28-07 tests.
    const RUN: &str = "20261019-0042-abcd";

    /// The record a grant writes, which holds no cap.
    fn opt_in_record() -> DriverOptIn {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, _rx) = ctx_with_project(dir.path());
        registry::record_opt_in(&mut ctx.config, ALIAS).expect("opt in");
        ctx.config.projects[ALIAS]
            .driver_opt_in
            .clone()
            .expect("a record")
    }

    #[test]
    fn every_prompt_names_the_alias_and_offers_the_same_two_keys() {
        let cases = [
            (DriverAction::ToggleOptIn, false),
            (DriverAction::ToggleOptIn, true),
            (DriverAction::StopLauncher, false),
            (DriverAction::StopLauncher, true),
        ];

        for (action, opted_in) in cases {
            let record = opted_in.then(opt_in_record);
            let prompt = prompt_text(ALIAS, action, record.as_ref(), RUN);
            assert!(
                prompt.contains(ALIAS),
                "{action:?}/{opted_in} must name the alias, got: {prompt}"
            );
            assert!(
                prompt.ends_with("[y/n]"),
                "{action:?}/{opted_in} must offer the same two keys as every other \
                 confirmation in the tree, got: {prompt}"
            );
        }

        // The two directions that take something away are red; the one that
        // grants something is not. A prompt that warned in the wrong direction
        // would be worse than an unstyled one.
        assert_eq!(prompt_color(DriverAction::StopLauncher, false), Color::Red);
        assert_eq!(prompt_color(DriverAction::ToggleOptIn, true), Color::Red);
        assert_eq!(prompt_color(DriverAction::ToggleOptIn, false), Color::Reset);
    }

    /// C12 / D-13 (T-31-04, WR-02): neither opt-in prompt claims a gate or says a
    /// run can or cannot start. Each states what the record feeds now, which is
    /// the PR caps `launcher::push::policy_for` reads and nothing else, and each
    /// still names the alias (through `render_for_terminal`).
    #[test]
    fn the_opt_in_prompts_say_what_the_record_feeds_and_claim_no_gate() {
        let mut record = opt_in_record();
        let withdraw = prompt_text(ALIAS, DriverAction::ToggleOptIn, Some(&record), "");
        assert_eq!(
            withdraw,
            format!(
                "Withdraw the driver opt-in for \"{ALIAS}\"? Its PR caps stop applying; \
                 the push step falls back to the defaults. [y/n]"
            )
        );
        // Caps from config.json go with the record, whichever of the two is set.
        for (per_24h, per_run) in [(Some(3), None), (None, Some(1))] {
            record.pr_cap_per_24h = per_24h;
            record.pr_cap_per_run = per_run;
            assert_eq!(
                prompt_text(ALIAS, DriverAction::ToggleOptIn, Some(&record), ""),
                format!(
                    "Withdraw the driver opt-in for \"{ALIAS}\"? The PR caps set in \
                     config.json are deleted; the push step falls back to the defaults. [y/n]"
                )
            );
        }
        let allow = prompt_text(ALIAS, DriverAction::ToggleOptIn, None, "");
        assert_eq!(
            allow,
            format!(
                "Record a driver opt-in for \"{ALIAS}\"? The push step reads its PR caps \
                 from it; without one it uses the defaults. [y/n]"
            )
        );
        for prompt in [&withdraw, &allow] {
            for claim in ["namespace", "gate", "new run", "be driven"] {
                assert!(
                    !prompt.to_lowercase().contains(&claim.to_lowercase()),
                    "an opt-in prompt claims {claim:?}, which nothing backs any more: {prompt}"
                );
            }
        }
    }

    /// The prompt escapes a hostile alias through the one composition, in both
    /// opt-in directions.
    #[test]
    fn the_opt_in_prompts_escape_a_hostile_alias() {
        let hostile = "x\u{1b}[2J\u{202e}y\u{200b}z";
        for opted_in in [true, false] {
            let record = opted_in.then(opt_in_record);
            let prompt = prompt_text(hostile, DriverAction::ToggleOptIn, record.as_ref(), "");
            assert!(
                !prompt.chars().any(|c| c.is_control() && c != '\n'),
                "a control character reached the prompt: {prompt:?}"
            );
            assert!(
                !prompt.contains('\u{202e}') && !prompt.contains('\u{200b}'),
                "an invisible formatting character reached the prompt: {prompt:?}"
            );
        }
    }

    // ── 28-07: the launcher stop confirmation ────────────────────────────

    #[test]
    fn launcher_stop_prompt_names_the_run_the_alias_and_the_whole_scope() {
        let prompt = prompt_text(ALIAS, DriverAction::StopLauncher, None, RUN);
        assert_eq!(
            prompt,
            format!(
                "Kill launcher run {RUN} on \"{ALIAS}\"? Its whole sandbox scope is stopped \
                 now, mid-dispatch, and the in-flight work is not reported. To let the driver \
                 finish its current dispatch and end, use [c] then stop. [y/n]"
            )
        );
    }

    #[test]
    fn launcher_stop_prompt_escapes_a_hostile_alias_and_run_id() {
        let hostile = "x\u{1b}[2J\u{202e}y\u{200b}z";
        let prompt = prompt_text(hostile, DriverAction::StopLauncher, None, hostile);
        assert!(
            prompt.starts_with("Kill launcher run "),
            "the prompt was not built at all: {prompt:?}"
        );
        assert!(
            !prompt.chars().any(|c| c.is_control() && c != '\n'),
            "a control character reached the prompt: {prompt:?}"
        );
        assert!(
            !prompt.contains('\u{202e}') && !prompt.contains('\u{200b}'),
            "an invisible formatting character reached the prompt: {prompt:?}"
        );
    }

    #[test]
    fn launcher_stop_confirming_sends_the_confirmed_run_id_and_cancelling_sends_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, mut rx) = ctx_with_project(dir.path());

        for key in [KeyCode::Char('n'), KeyCode::Esc] {
            let mut screen = DriverConfirmScreen::new_launcher_stop(ALIAS.to_string(), RUN.into());
            let action = screen.handle_key(key, KeyModifiers::NONE, &mut ctx);
            assert!(matches!(action, ScreenAction::Pop), "{key:?} must pop");
            assert!(rx.try_recv().is_err(), "{key:?} must dispatch nothing");
        }

        let mut screen = DriverConfirmScreen::new_launcher_stop(ALIAS.to_string(), RUN.into());
        let action = screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Pop));
        let sent = rx.try_recv().expect("a confirmed stop must dispatch");
        let Action::LauncherStopRequested { alias, run_id } = sent else {
            panic!("expected LauncherStopRequested, got {sent:?}");
        };
        assert_eq!((alias.as_str(), run_id.as_str()), (ALIAS, RUN));
        assert!(rx.try_recv().is_err(), "exactly one request");
    }

    #[test]
    fn launcher_stop_is_not_gated_on_the_driver_opt_in() {
        // Withdrawing an opt-in must never strand a live sandboxed run.
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, mut rx) = ctx_with_project(dir.path());
        assert!(!registry::is_opted_in(&ctx.config, ALIAS));
        let mut screen = DriverConfirmScreen::new_launcher_stop(ALIAS.to_string(), RUN.into());
        screen.handle_key(KeyCode::Char('y'), KeyModifiers::NONE, &mut ctx);
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn declining_dispatches_nothing_and_pops() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, mut rx) = ctx_with_project(dir.path());
        registry::record_opt_in(&mut ctx.config, ALIAS).expect("opt in");

        for key in [KeyCode::Char('n'), KeyCode::Esc] {
            let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
            let action = screen.handle_key(key, KeyModifiers::NONE, &mut ctx);
            assert!(matches!(action, ScreenAction::Pop), "{key:?} must pop");
            assert!(
                rx.try_recv().is_err(),
                "{key:?} must dispatch nothing — a confirmation that acts on a \
                 decline is not a confirmation"
            );
        }

        // Any other key is consumed and does nothing at all.
        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        let action = screen.handle_key(KeyCode::Char('z'), KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::None));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn both_confirmations_keep_the_driver_tab_behind_them() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let dir = tempfile::tempdir().expect("temp dir");
        let (ctx, _rx) = ctx_with_project(dir.path());
        for (screen, title) in [
            (
                DriverConfirmScreen::new_launcher_stop(ALIAS.to_string(), RUN.to_string()),
                "Kill driver run",
            ),
            (
                DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn),
                "Record driver opt-in",
            ),
        ] {
            let mut t = Terminal::new(TestBackend::new(80, 24)).unwrap();
            t.draw(|f| screen.render(f, f.area(), &ctx)).unwrap();
            let buf = t.backend().buffer();
            let text: String = (0..24u16)
                .map(|y| (0..80u16).map(|x| buf[(x, y)].symbol()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(text.contains(title), "{text}");
            assert!(
                text.contains("Project: proj"),
                "the Driver tab is behind {title:?}:\n{text}"
            );
            assert!(
                !text.contains(" GSD Manager "),
                "not the dashboard:\n{text}"
            );
        }
    }

    #[test]
    fn every_driver_confirmation_renders_as_a_popup_with_buttons() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let dir = tempfile::tempdir().expect("temp dir");
        let (ctx, _rx) = ctx_with_project(dir.path());
        for (action, title) in [
            (DriverAction::ToggleOptIn, "Record driver opt-in"),
            (DriverAction::StopLauncher, "Kill driver run"),
        ] {
            let screen = DriverConfirmScreen::new_launcher_stop(ALIAS.to_string(), RUN.to_string());
            let screen = if action == DriverAction::StopLauncher {
                screen
            } else {
                DriverConfirmScreen::new(ALIAS.to_string(), action)
            };
            let mut t = Terminal::new(TestBackend::new(110, 40)).unwrap();
            t.draw(|f| screen.render(f, f.area(), &ctx)).unwrap();
            let buf = t.backend().buffer();
            let text: String = (0..40u16)
                .map(|y| {
                    (0..110u16)
                        .map(|x| buf[(x, y)].symbol())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(text.contains(title), "{action:?}: title missing");
            assert!(text.contains(ALIAS), "{action:?}: alias missing");
            assert!(
                text.contains("[ Yes ]") && text.contains("[ No ]"),
                "{action:?}: buttons missing"
            );
            assert!(!text.contains("[y/n]"), "{action:?}: legacy hint remains");
        }
    }

    /// WR-01 (T-31-26): the grant popup shows only the consent prompt. Phase 31
    /// deleted the goal layer, so a list of "files whose bytes can reach a model
    /// prompt", a description of the retired seams and a promised re-confirmation
    /// would each describe a control nothing performs. Single words are asserted
    /// because the popup wraps at word boundaries.
    #[test]
    fn the_grant_popup_shows_no_disclosure_of_retired_seams() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let dir = tempfile::tempdir().expect("temp dir");
        // A CLAUDE.md on disk makes the old disclosure list a file.
        std::fs::write(dir.path().join("CLAUDE.md"), b"x").expect("write");
        let (ctx, _rx) = ctx_with_project(dir.path());
        let screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        let mut t = Terminal::new(TestBackend::new(110, 40)).unwrap();
        t.draw(|f| screen.render(f, f.area(), &ctx)).unwrap();
        let buf = t.backend().buffer();
        let text: String = (0..40u16)
            .map(|y| {
                (0..110u16)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Record driver opt-in"),
            "title missing:\n{text}"
        );
        assert!(text.contains(ALIAS), "alias missing:\n{text}");
        assert!(
            text.contains("[ Yes ]") && text.contains("[ No ]"),
            "buttons missing:\n{text}"
        );
        for retired in ["seam", "digest", "CLAUDE.md", "=="] {
            assert!(
                !text.contains(retired),
                "the grant popup still discloses a retired control ({retired:?}):\n{text}"
            );
        }
    }

    #[test]
    fn enter_on_the_default_focus_declines_and_dispatches_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, mut rx) = ctx_with_project(dir.path());
        registry::record_opt_in(&mut ctx.config, ALIAS).expect("opt in");
        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        let action = screen.handle_key(KeyCode::Enter, KeyModifiers::NONE, &mut ctx);
        assert!(matches!(action, ScreenAction::Pop));
        assert!(
            rx.try_recv().is_err(),
            "a stray Enter must dispatch nothing"
        );
    }

    #[test]
    fn clicking_no_declines_and_a_stray_click_is_inert() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;
        let dir = tempfile::tempdir().expect("temp dir");
        let (mut ctx, mut rx) = ctx_with_project(dir.path());
        registry::record_opt_in(&mut ctx.config, ALIAS).expect("opt in");
        let mut screen = DriverConfirmScreen::new(ALIAS.to_string(), DriverAction::ToggleOptIn);
        let mut t = Terminal::new(TestBackend::new(110, 40)).unwrap();
        t.draw(|f| screen.render(f, f.area(), &ctx)).unwrap();
        let buf = t.backend().buffer();
        let text: String = (0..40u16)
            .map(|y| {
                (0..110u16)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let at = |label: &str| {
            let (column, row) =
                crate::ui::screens::confirm_popup::locate(&text, label).expect("button drawn");
            MouseInput::Click {
                column,
                row,
                double: false,
            }
        };
        let stray = MouseInput::Click {
            column: 0,
            row: 0,
            double: false,
        };
        assert!(matches!(
            screen.handle_mouse(stray, &mut ctx),
            ScreenAction::None
        ));
        assert!(matches!(
            screen.handle_mouse(at("[ No ]"), &mut ctx),
            ScreenAction::Pop
        ));
        assert!(rx.try_recv().is_err(), "clicking No must dispatch nothing");
    }
}
