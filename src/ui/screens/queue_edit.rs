//! Edits of a project's queue, off the UI thread.
//!
//! An edit names its row by index and command, as the user saw it. It changes the list
//! on screen at once and `QUEUE.md` on the write lane, so edits made in a row reach the
//! file in that order. A file whose row is another one by then is left alone: the user
//! would lose an entry he never looked at.

use super::{AppContext, ScreenAction};
use crate::app::DetailSubView;
use crate::background::Job;
use crate::state_reader::queue_md::{self, QueuedAction};
use std::time::Instant;

const EDIT: Job = Job::write("edit queue");

/// One change of a queue.
#[derive(Debug, Clone)]
pub(super) enum QueueEdit {
    Append(String),
    Remove {
        index: usize,
        command: String,
    },
    /// Swap the row at `index` with the one at `with`.
    Swap {
        index: usize,
        command: String,
        with: usize,
    },
}

impl QueueEdit {
    /// Change `actions`, or nothing and `false` when the row is not the one the user saw.
    fn apply(&self, actions: &mut Vec<QueuedAction>) -> bool {
        let is_at = |index: usize, command: &str| {
            actions
                .get(index)
                .is_some_and(|action| action.command == command)
        };
        match self {
            QueueEdit::Append(command) => actions.push(QueuedAction {
                command: command.clone(),
            }),
            QueueEdit::Remove { index, command } if is_at(*index, command) => {
                actions.remove(*index);
            }
            QueueEdit::Swap {
                index,
                command,
                with,
            } if is_at(*index, command) && *with < actions.len() => actions.swap(*index, *with),
            QueueEdit::Remove { .. } | QueueEdit::Swap { .. } => return false,
        }
        true
    }
}

/// The entry of `alias`'s queue under the cursor.
pub(super) fn selected(ctx: &AppContext, alias: &str) -> Option<(usize, String)> {
    let index = super::detail::selected_row(&DetailSubView::Queue, alias, ctx);
    let action = ctx.project_states.get(alias)?.queued_actions.get(index)?;
    Some((index, action.command.clone()))
}

/// Make `edit` in the queue of `alias` and say `done` once it is in the file.
pub(super) fn edit_queue(
    ctx: &mut AppContext,
    alias: &str,
    edit: QueueEdit,
    done: Option<String>,
) -> ScreenAction {
    let Some(project) = ctx.config.projects.get(alias) else {
        return ScreenAction::SetStatusMessage("Project not found".to_string());
    };
    let planning = project.path.join(".planning");
    if let Some(state) = ctx.project_states.get_mut(alias) {
        edit.apply(&mut state.queued_actions);
    }
    clamp_selection(ctx, alias);
    ctx.needs_redraw = true;

    let alias = alias.to_string();
    ctx.run_in_background(EDIT, move || {
        let read = queue_md::try_load_queue(&planning);
        let (mut actions, outcome) = match read {
            // The entries in the file are unknown, so writing it would lose them.
            Err(e) => {
                let error = format!("Queue error: cannot read QUEUE.md: {e}");
                (Vec::new(), Err(error))
            }
            Ok(mut actions) => {
                let outcome = if edit.apply(&mut actions) {
                    queue_md::save_queue(&planning, &actions)
                        .map_err(|e| format!("Queue error: {e}"))
                } else {
                    Err("The queue changed on disk, nothing was done".to_string())
                };
                (actions, outcome)
            }
        };
        if outcome.is_err() {
            actions = queue_md::load_queue(&planning);
        }
        Box::new(move |ctx| {
            // With another edit on its way, the list on screen is ahead of this answer.
            if !ctx.background.is_running(EDIT) {
                if let Some(state) = ctx.project_states.get_mut(&alias) {
                    state.queued_actions = actions;
                }
                clamp_selection(ctx, &alias);
            }
            if let Some(message) = outcome.map_or_else(Some, |()| done) {
                ctx.status_message = Some((message, Instant::now()));
            }
            ctx.needs_redraw = true;
            ScreenAction::None
        })
    })
}

fn clamp_selection(ctx: &mut AppContext, alias: &str) {
    let len = ctx
        .project_states
        .get(alias)
        .map_or(0, |state| state.queued_actions.len());
    if let Some(cache) = ctx.view_cache.get_mut(alias) {
        cache.queue_selected = cache.queue_selected.min(len.saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::testing::{connect, next_done};
    use crate::config::RegisteredProject;
    use crate::ui::screens::tests::ctx_with_aliases;
    use std::path::PathBuf;

    const ALIAS: &str = "alpha";

    fn actions(commands: &[&str]) -> Vec<QueuedAction> {
        commands
            .iter()
            .map(|command| QueuedAction {
                command: command.to_string(),
            })
            .collect()
    }

    /// A project with `commands` queued, on disk and on screen.
    fn project(commands: &[&str]) -> (AppContext, PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        std::fs::create_dir_all(&planning).unwrap();
        queue_md::save_queue(&planning, &actions(commands)).unwrap();
        let mut ctx = ctx_with_aliases(&[ALIAS]);
        ctx.config.projects.insert(
            ALIAS.to_string(),
            RegisteredProject {
                path: dir.path().to_path_buf(),
                added: "2026-12-22".to_string(),
                driver_opt_in: None,
                extra: Default::default(),
            },
        );
        let state = ctx.project_states.get_mut(ALIAS).unwrap();
        state.queued_actions = actions(commands);
        ctx.view_cache.entry(ALIAS.to_string()).or_default();
        (ctx, planning, dir)
    }

    fn names(actions: &[QueuedAction]) -> Vec<&str> {
        actions.iter().map(|a| a.command.as_str()).collect()
    }

    fn shown(ctx: &AppContext) -> Vec<&str> {
        names(&ctx.project_states[ALIAS].queued_actions)
    }

    fn remove_selected(ctx: &mut AppContext) {
        let (index, command) = selected(ctx, ALIAS).unwrap();
        let done = Some(format!("Removed: {command}"));
        edit_queue(ctx, ALIAS, QueueEdit::Remove { index, command }, done);
    }

    /// The second one is pressed before the first has reached the file. The cursor stays
    /// on index 1, where the user now sees "c".
    #[tokio::test]
    async fn two_quick_removals_remove_the_two_rows_the_user_saw() {
        let (mut ctx, planning, _dir) = project(&["a", "b", "c", "d"]);
        let mut rx = connect(&mut ctx);
        ctx.view_cache.get_mut(ALIAS).unwrap().queue_selected = 1;
        remove_selected(&mut ctx);
        assert_eq!(shown(&ctx), ["a", "c", "d"], "the list changes at once");
        remove_selected(&mut ctx);
        assert_eq!(shown(&ctx), ["a", "d"]);

        next_done(&mut rx).await.apply(&mut ctx);
        assert_eq!(
            shown(&ctx),
            ["a", "d"],
            "the first answer brings nothing back"
        );
        next_done(&mut rx).await.apply(&mut ctx);
        assert_eq!(shown(&ctx), ["a", "d"]);
        assert_eq!(names(&queue_md::load_queue(&planning)), ["a", "d"]);
        assert_eq!(ctx.status_message.as_ref().unwrap().0, "Removed: c");
    }

    #[tokio::test]
    async fn a_queue_that_changed_on_disk_is_not_edited_blindly() {
        for edit in [
            QueueEdit::Remove {
                index: 0,
                command: "a".to_string(),
            },
            QueueEdit::Swap {
                index: 0,
                command: "a".to_string(),
                with: 1,
            },
        ] {
            let (mut ctx, planning, _dir) = project(&["a", "b"]);
            let mut rx = connect(&mut ctx);
            queue_md::save_queue(&planning, &actions(&["new", "a", "b"])).unwrap();
            edit_queue(&mut ctx, ALIAS, edit, Some("done".to_string()));
            next_done(&mut rx).await.apply(&mut ctx);

            assert_eq!(names(&queue_md::load_queue(&planning)), ["new", "a", "b"]);
            assert_eq!(shown(&ctx), ["new", "a", "b"], "the screen shows the file");
            let status = &ctx.status_message.as_ref().unwrap().0;
            assert!(status.contains("changed on disk"), "{status}");
        }
    }

    /// An entry that someone else added meanwhile stays.
    #[test]
    fn an_entry_is_appended_to_the_file_as_it_is_now() {
        let (mut ctx, planning, _dir) = project(&["a"]);
        queue_md::save_queue(&planning, &actions(&["a", "b"])).unwrap();
        edit_queue(&mut ctx, ALIAS, QueueEdit::Append("c".to_string()), None);
        assert_eq!(names(&queue_md::load_queue(&planning)), ["a", "b", "c"]);
        assert_eq!(shown(&ctx), ["a", "b", "c"]);
    }

    /// The user could not see its entries, so an edit must not replace them.
    #[test]
    fn an_unreadable_queue_is_not_edited() {
        const BYTES: &[u8] = b"# Queue\n\n- a\n- b \xff\n";
        for (file, other) in [
            ("meta-manager/QUEUE.md", "QUEUE.md"),
            ("QUEUE.md", "meta-manager/QUEUE.md"),
        ] {
            let (mut ctx, planning, _dir) = project(&[]);
            std::fs::create_dir_all(planning.join("meta-manager")).unwrap();
            std::fs::write(planning.join(file), BYTES).unwrap();

            let done = Some("Queued: new".to_string());
            edit_queue(&mut ctx, ALIAS, QueueEdit::Append("new".to_string()), done);

            let kept = std::fs::read(planning.join(file)).unwrap_or_default();
            assert_eq!(
                String::from_utf8_lossy(&kept),
                String::from_utf8_lossy(BYTES),
                "{file} keeps its bytes"
            );
            assert!(!planning.join(other).exists(), "{file}: no second file");
            let status = &ctx.status_message.as_ref().unwrap().0;
            assert!(status.contains("cannot read QUEUE.md"), "{status}");
            assert!(!shown(&ctx).contains(&"new"), "{file}");
        }
    }

    #[test]
    fn removing_the_last_row_moves_the_cursor_up() {
        let (mut ctx, _planning, _dir) = project(&["a", "b"]);
        ctx.view_cache.get_mut(ALIAS).unwrap().queue_selected = 1;
        remove_selected(&mut ctx);
        assert_eq!(ctx.view_cache[ALIAS].queue_selected, 0);
        remove_selected(&mut ctx);
        assert_eq!(ctx.view_cache[ALIAS].queue_selected, 0);
        assert_eq!(selected(&ctx, ALIAS), None);
    }
}
