//! What the tabs of the detail view read from disk, off the UI thread.
//!
//! An answer goes into the view cache of the project it was read for, also when another
//! tab or project is shown by then, unless the alias stands for another folder by then.
//! Where a tab shows one directory or file at a time, the answer is dropped if the user
//! has gone on to another one.

use super::{AppContext, DefaultsEditTarget, ProjectViewCache, ScreenAction};
use crate::archive::ArchiveDepth;
use crate::background::Job;
use crate::browser::{self, BrowserDepth, BrowserEntry};
use crate::state_reader::backlog::{self, BacklogItem};
use crate::state_reader::{config_json, ProjectPresence};
use crate::text::Untrusted;
use std::path::PathBuf;
use std::time::Instant;

const BACKLOG: Job = Job::read("list backlog");
pub(super) const BACKLOG_ITEM: Job = Job::read("read backlog item");
const DOCS: Job = Job::read("list docs");
const FILE: Job = Job::read("read file to show");
/// In order with the writes, so that it reads what the edits before it have saved and no older
/// answer replaces theirs.
pub(super) const CONFIG: Job = Job::read_in_order("read settings");

/// The folder `alias` stands for. An answer is dropped when this is no longer what it was
/// at the request.
fn folder(ctx: &AppContext, alias: &str) -> Option<PathBuf> {
    Some(ctx.config.projects.get(alias)?.path.clone())
}

fn planning_dir(ctx: &AppContext, alias: &str) -> Option<PathBuf> {
    Some(folder(ctx, alias)?.join(".planning"))
}

/// Whether `alias` has a `.planning/` directory, as far as its last read knows.
///
/// A project without a state counts as having one: nobody knows yet, and asking the disk
/// here would block. So the job behind the key has to look for itself, as
/// `queue_md::save_queue` does, which refuses and creates nothing.
pub(super) fn has_planning(ctx: &AppContext, alias: &str) -> bool {
    ctx.config.projects.contains_key(alias)
        && ctx
            .project_states
            .get(alias)
            .is_none_or(|state| state.presence == ProjectPresence::Present)
}

/// Whether the last read of `alias` found its folder, but no `.planning/` in it: GSD has
/// not started there yet. Not so for a missing folder, nor before the first read.
pub(super) fn is_new_to_gsd(ctx: &AppContext, alias: &str) -> bool {
    ctx.project_states
        .get(alias)
        .is_some_and(|state| state.presence == ProjectPresence::NoPlanning)
}

/// Do `read` in the background and `put` what it found into the view cache of `alias`.
fn fill<T: Send + 'static>(
    ctx: &mut AppContext,
    alias: &str,
    job: Job,
    read: impl FnOnce() -> T + Send + 'static,
    put: impl FnOnce(&mut ProjectViewCache, T) + Send + 'static,
) {
    let asked = folder(ctx, alias);
    let alias = alias.to_string();
    let _ = ctx.run_in_background(job, move || {
        let found = read();
        Box::new(move |ctx| {
            if folder(ctx, &alias) != asked {
                return ScreenAction::None;
            }
            if let Some(cache) = ctx.view_cache.get_mut(&alias) {
                put(cache, found);
                ctx.needs_redraw = true;
            }
            ScreenAction::None
        })
    });
}

/// Read the Backlog tab's list, unless that is under way. The present one stays on screen
/// until the answer.
pub(super) fn load_backlog(ctx: &mut AppContext, alias: &str) {
    let planning = planning_dir(ctx, alias);
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    cache.backlog_opened = true;
    let Some(planning) = planning else {
        return;
    };
    if std::mem::replace(&mut cache.loading_backlog, true) {
        return;
    }
    let asked = folder(ctx, alias);
    let project = alias.to_string();
    let refused = ctx.run_in_background(BACKLOG, move || {
        let items = backlog::parse_backlog_items(&planning);
        Box::new(move |ctx| {
            if folder(ctx, &project) != asked {
                return ScreenAction::None;
            }
            let Some(cache) = ctx.view_cache.get_mut(&project) else {
                return ScreenAction::None;
            };
            cache.loading_backlog = false;
            show_backlog(cache, items);
            let pane_open = cache.backlog_expanded;
            ctx.needs_redraw = true;
            if std::mem::take(&mut cache.reload_backlog) {
                load_backlog(ctx, &project);
            } else if pane_open {
                load_backlog_item(ctx, &project);
            }
            ScreenAction::None
        })
    });
    if let ScreenAction::SetStatusMessage(why) = refused {
        // No answer will come, so the next request has to start a read of its own.
        if let Some(cache) = ctx.view_cache.get_mut(alias) {
            cache.loading_backlog = false;
        }
        ctx.status_message = Some((why, Instant::now()));
    }
}

/// The project changed: read its Backlog again if the tab was opened. A change during a
/// read may have come too late for it, so another one follows.
pub(super) fn reload_backlog(ctx: &mut AppContext, alias: &str) {
    match ctx.view_cache.get_mut(alias) {
        Some(cache) if cache.loading_backlog => cache.reload_backlog = true,
        Some(cache) if cache.backlog_opened => load_backlog(ctx, alias),
        _ => {}
    }
}

/// Put a new list on the tab, with the cursor on the item it was on. That item keeps its
/// old text until the new one is read. When the item is gone, its pane closes.
fn show_backlog(cache: &mut ProjectViewCache, mut items: Vec<BacklogItem>) {
    let old = cache.backlog_items.get_mut(cache.backlog_selected);
    let same = old.and_then(|old| {
        let index = items
            .iter()
            .position(|item| item.dir_name == old.dir_name)?;
        items[index].content = old.content.take();
        Some(index)
    });
    cache.backlog_selected = same.unwrap_or_else(|| {
        cache.backlog_expanded = false;
        cache.backlog_scroll = 0;
        cache.backlog_selected.min(items.len().saturating_sub(1))
    });
    cache.backlog_items = items;
}

/// Read the text of the backlog item under the cursor. The present one stays until the
/// answer.
pub(super) fn load_backlog_item(ctx: &mut AppContext, alias: &str) {
    let Some(planning) = planning_dir(ctx, alias) else {
        return;
    };
    let Some(cache) = ctx.view_cache.get_mut(alias) else {
        return;
    };
    let Some(item) = cache.backlog_items.get(cache.backlog_selected) else {
        return;
    };
    let dir = item.dir_name.clone();
    cache.backlog_text_reads += 1;
    let read = cache.backlog_text_reads;
    let name = dir.clone();
    fill(
        ctx,
        alias,
        BACKLOG_ITEM,
        // A PATH SEGMENT, so the raw bytes are what the filesystem needs.
        move || backlog::load_backlog_content(&planning, name.as_raw_for_logic_only()),
        move |cache, content| {
            // These reads run side by side, and only the last one is sure to be current.
            if cache.backlog_text_reads != read {
                return;
            }
            let item = cache
                .backlog_items
                .iter_mut()
                .find(|item| item.dir_name == dir);
            if let Some(item) = item {
                // A file BODY read off disk; the carrier travels with it.
                item.content = content.map(Untrusted::from_untrusted_source);
            }
        },
    );
}

/// Where the Files browser is: its directory, and the open file at the View depth.
fn docs_place(cache: &ProjectViewCache) -> (Option<PathBuf>, Option<PathBuf>) {
    let file = cache
        .browser_file_path
        .clone()
        .filter(|_| cache.browser_depth == BrowserDepth::View);
    (cache.browser_current_dir.clone(), file)
}

/// The Files browser on its first visit: the active phase's directory, or the planning
/// root when there is none. Later visits keep the place the user left. A project without
/// `.planning/` has no place to keep: the state that brings the folder opens it.
pub(super) fn open_docs(ctx: &mut AppContext, alias: &str) {
    if is_new_to_gsd(ctx, alias) {
        return;
    }
    let planning = planning_dir(ctx, alias);
    let state = ctx.project_states.get(alias).cloned();
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    let (Some(planning), Some(state), None) = (planning, state, &cache.browser_current_dir) else {
        return;
    };
    fill(
        ctx,
        alias,
        DOCS,
        move || {
            let dir = browser::resolve_active_phase_dir(&planning, &state);
            let entries = browser::list_docs_dir(&dir, Some(&planning));
            (planning, dir, entries)
        },
        |cache, (planning, dir, entries)| {
            if cache.browser_current_dir.is_none() {
                cache.browser_root = Some(planning);
                cache.browser_entry_dir = Some(dir.clone());
                show_docs_dir(cache, dir, entries);
            }
        },
    );
}

/// Go to `dir` in the Files browser. The present listing stays until the new one is
/// there.
pub(super) fn open_docs_dir(ctx: &mut AppContext, alias: &str, dir: PathBuf) {
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    let root = cache.browser_root.clone();
    let from = docs_place(cache);
    fill(
        ctx,
        alias,
        DOCS,
        move || (browser::list_docs_dir(&dir, root.as_deref()), dir),
        move |cache, (entries, dir)| {
            if docs_place(cache) == from {
                show_docs_dir(cache, dir, entries);
            }
        },
    );
}

fn show_docs_dir(cache: &mut ProjectViewCache, dir: PathBuf, entries: Vec<BrowserEntry>) {
    cache.browser_entries = entries;
    cache.browser_current_dir = Some(dir);
    cache.browser_selected = 0;
    cache.browser_scroll_offset = 0;
    cache.browser_depth = BrowserDepth::List;
    cache.browser_file_content = None;
    cache.browser_file_name = None;
}

/// Open the file `entry` in the Files browser.
pub(super) fn open_docs_file(ctx: &mut AppContext, alias: &str, entry: BrowserEntry) {
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    cache.browser_file_content = None;
    cache.browser_file_path = Some(entry.path.clone());
    cache.browser_file_name = Some(entry.name);
    cache.browser_depth = BrowserDepth::View;
    cache.browser_scroll_offset = 0;
    let shown = docs_place(cache);
    let path = entry.path;
    fill(
        ctx,
        alias,
        FILE,
        move || browser::read_md_file(&path),
        move |cache, text| {
            if docs_place(cache) == shown {
                cache.browser_file_content = Some(text);
            }
        },
    );
}

/// Read the milestone file `path`, which the Milestones tab was just switched to.
pub(super) fn load_archive_file(ctx: &mut AppContext, alias: &str, path: PathBuf) {
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    cache.archive_file_content = None;
    cache.archive_file_path = Some(path.clone());
    let shown = path.clone();
    fill(
        ctx,
        alias,
        FILE,
        move || browser::read_md_file(&path),
        move |cache, text| {
            if matches!(cache.archive_depth, ArchiveDepth::FileView { .. })
                && cache.archive_file_path.as_ref() == Some(&shown)
            {
                cache.archive_file_content = Some(text);
            }
        },
    );
}

/// Which file of `scope` the last load could not use, and why, for the empty tab and the
/// status line alike. Not escaped: whoever draws it does that.
pub(super) fn config_problem(
    cache: &ProjectViewCache,
    scope: DefaultsEditTarget,
) -> Option<String> {
    let (file, reason) = match scope {
        DefaultsEditTarget::Project => (".planning/config.json", &cache.defaults_config_error),
        DefaultsEditTarget::Global => (
            "$GSD_HOME/.gsd/defaults.json",
            &cache.defaults_user_config_error,
        ),
    };
    Some(format!("{file} {}", reason.as_deref()?))
}

/// The two files behind the Config tab, and then `done` in the status line, or the reason
/// why the file of the scope on screen cannot be used.
pub(super) fn open_settings(ctx: &mut AppContext, alias: &str, done: Option<&'static str>) {
    open_settings_with(ctx, alias, config_json::user_defaults_path(), done);
}

/// [`open_settings`] with `user` as the global file.
fn open_settings_with(
    ctx: &mut AppContext,
    alias: &str,
    user: Option<PathBuf>,
    done: Option<&'static str>,
) {
    let project = planning_dir(ctx, alias).map(|planning| planning.join("config.json"));
    let cache = ctx.view_cache.entry(alias.to_string()).or_default();
    // The global file is resolved once and stored, so the file the tab loads is the file
    // it writes.
    cache.defaults_user_path = user.clone();
    let had_user = cache.defaults_user_config.is_some();
    let asked = folder(ctx, alias);
    let alias = alias.to_string();
    let _ = ctx.run_in_background(CONFIG, move || {
        let project = project.map(|path| config_json::load_config_file(&path));
        let user = user.map_or(Ok(None), |path| config_json::load_config_file(&path));
        Box::new(move |ctx| {
            if folder(ctx, &alias) != asked {
                return ScreenAction::None;
            }
            if let Some(cache) = ctx.view_cache.get_mut(&alias) {
                super::detail::adopt_config(cache, |cache| {
                    if let Some(project) = project {
                        cache.defaults_config_error = project.as_ref().err().cloned();
                        cache.defaults_config = project.ok().flatten();
                    }
                    cache.defaults_user_config_error = user.as_ref().err().cloned();
                    // Without a file, the empty one that `g` made up meanwhile stays.
                    if !matches!(user, Ok(None)) || had_user {
                        cache.defaults_user_config = user.ok().flatten();
                    }
                    super::detail::fill_absent_global_config(cache);
                });
            }
            if let Some(done) = done {
                let cache = ctx.view_cache.get(&alias);
                let problem = cache.and_then(|c| config_problem(c, c.defaults_edit_target));
                let status = problem.unwrap_or_else(|| done.to_string());
                ctx.status_message = Some((status, Instant::now()));
            }
            ctx.needs_redraw = true;
            ScreenAction::None
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::background::testing::{connect, next_done};
    use crate::config::RegisteredProject;
    use crate::ui::screens::tests::ctx_with_aliases;

    const ALIAS: &str = "alpha";

    /// A project with `.planning/{config.json,one.md,docs/two.md,phases/999.1-idea/}`.
    fn project() -> (AppContext, PathBuf, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let planning = dir.path().join(".planning");
        std::fs::create_dir_all(planning.join("docs")).unwrap();
        std::fs::create_dir_all(planning.join("phases/999.1-idea")).unwrap();
        std::fs::write(planning.join("phases/999.1-idea/NOTE.md"), "# An idea\n").unwrap();
        std::fs::write(planning.join("one.md"), "first").unwrap();
        std::fs::write(planning.join("docs/two.md"), "second").unwrap();
        std::fs::write(planning.join("config.json"), r#"{"mode":"yolo"}"#).unwrap();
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
        let cache = ctx.view_cache.entry(ALIAS.to_string()).or_default();
        cache.browser_root = Some(planning.clone());
        cache.browser_current_dir = Some(planning.clone());
        (ctx, planning, dir)
    }

    fn file(planning: &std::path::Path, name: &str) -> BrowserEntry {
        BrowserEntry {
            name: Untrusted::from_untrusted_source(name.to_string()),
            path: planning.join(name),
            is_dir: false,
        }
    }

    #[test]
    fn docs_opened_without_planning_fill_when_the_folder_is_there() {
        use crate::app::DetailSubView;
        use crate::state_reader::parse_project_state;
        let (mut ctx, planning, dir) = project();
        ctx.view_cache.clear();
        ctx.detail_sub_view_per_project
            .insert(ALIAS.to_string(), DetailSubView::Browse);
        let aside = dir.path().join("aside");
        std::fs::rename(&planning, &aside).unwrap();
        let state = parse_project_state(&planning);
        assert_eq!(state.presence, ProjectPresence::NoPlanning);
        ctx.project_states.insert(ALIAS.to_string(), state);

        open_docs(&mut ctx, ALIAS);
        let stored = ctx.view_cache.get(ALIAS);
        assert!(stored.is_none_or(|cache| cache.browser_current_dir.is_none()));

        std::fs::rename(&aside, &planning).unwrap();
        let state = parse_project_state(&planning);
        ctx.project_states.insert(ALIAS.to_string(), state);
        super::super::detail::open_docs_when_loaded(ALIAS, &mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        assert_eq!(cache.browser_current_dir.as_deref(), Some(&*planning));
        assert!(!cache.browser_entries.is_empty());
    }

    /// The list is asked for on the Backlog tab and arrives when the user is elsewhere:
    /// the tab he is on stays, the list is there when he comes back.
    #[tokio::test]
    async fn an_answer_for_a_tab_the_user_left_fills_only_its_own_cache() {
        use crate::app::DetailSubView;
        let (mut ctx, _planning, _dir) = project();
        let mut rx = connect(&mut ctx);
        let tabs = &mut ctx.detail_sub_view_per_project;
        tabs.insert(ALIAS.to_string(), DetailSubView::Backlog);
        load_backlog(&mut ctx, ALIAS);
        assert!(ctx.view_cache[ALIAS].loading_backlog);
        // Coming back before the answer asks no second time.
        load_backlog(&mut ctx, ALIAS);
        let tabs = &mut ctx.detail_sub_view_per_project;
        tabs.insert(ALIAS.to_string(), DetailSubView::Queue);

        let action = next_done(&mut rx).await.apply(&mut ctx);
        assert!(matches!(action, ScreenAction::None));
        let cache = &ctx.view_cache[ALIAS];
        assert!(!cache.loading_backlog);
        assert_eq!(cache.backlog_items.len(), 1);
        assert_eq!(ctx.detail_sub_view_per_project[ALIAS], DetailSubView::Queue);
        assert!(!ctx.background.is_running(BACKLOG));
    }

    fn backlog_names(ctx: &AppContext) -> Vec<&str> {
        let items = &ctx.view_cache[ALIAS].backlog_items;
        let names = items.iter().map(|i| i.dir_name.as_raw_for_logic_only());
        names.collect()
    }

    #[tokio::test]
    async fn a_change_while_the_backlog_is_read_is_read_after_it() {
        let (mut ctx, planning, _dir) = project();
        let mut rx = connect(&mut ctx);
        load_backlog(&mut ctx, ALIAS);
        let first = next_done(&mut rx).await;
        std::fs::create_dir(planning.join("phases/999.2-later")).unwrap();
        reload_backlog(&mut ctx, ALIAS);
        first.apply(&mut ctx);
        assert_eq!(backlog_names(&ctx), ["999.1-idea"]);
        next_done(&mut rx).await.apply(&mut ctx);
        assert_eq!(backlog_names(&ctx), ["999.1-idea", "999.2-later"]);
        assert!(!ctx.view_cache[ALIAS].loading_backlog);
    }

    #[tokio::test]
    async fn an_older_text_of_a_backlog_item_does_not_replace_a_newer_one() {
        let (mut ctx, planning, _dir) = project();
        load_backlog(&mut ctx, ALIAS);
        let mut rx = connect(&mut ctx);
        load_backlog_item(&mut ctx, ALIAS);
        let older = next_done(&mut rx).await;
        std::fs::write(planning.join("phases/999.1-idea/NOTE.md"), "# Better\n").unwrap();
        load_backlog_item(&mut ctx, ALIAS);
        next_done(&mut rx).await.apply(&mut ctx);
        older.apply(&mut ctx);
        let item = &ctx.view_cache[ALIAS].backlog_items[0];
        let text = item.content.as_ref().unwrap().as_raw_for_logic_only();
        assert!(text.contains("# Better"), "{text}");
    }

    #[test]
    fn a_backlog_item_that_is_gone_takes_its_pane_with_it() {
        let (mut ctx, planning, _dir) = project();
        for name in ["999.2-b", "999.3-c"] {
            std::fs::create_dir(planning.join("phases").join(name)).unwrap();
        }
        load_backlog(&mut ctx, ALIAS);
        let cache = ctx.view_cache.get_mut(ALIAS).unwrap();
        cache.backlog_selected = 2;
        cache.backlog_expanded = true;
        cache.backlog_scroll = 5;
        std::fs::remove_dir(planning.join("phases/999.3-c")).unwrap();
        load_backlog(&mut ctx, ALIAS);
        assert_eq!(backlog_names(&ctx), ["999.1-idea", "999.2-b"]);
        let cache = &ctx.view_cache[ALIAS];
        assert_eq!(cache.backlog_selected, 1);
        assert!(!cache.backlog_expanded);
        assert_eq!(cache.backlog_scroll, 0);
    }

    #[tokio::test]
    async fn a_milestone_file_that_cannot_be_read_says_why() {
        let (mut ctx, planning, _dir) = project();
        let mut rx = connect(&mut ctx);
        let path = planning.join("milestones/v1.0-ROADMAP.md");
        std::fs::create_dir(planning.join("milestones")).unwrap();
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        ctx.view_cache.get_mut(ALIAS).unwrap().archive_depth = ArchiveDepth::FileView {
            milestone: "v1.0".to_string(),
            phase_idx: None,
            file_idx: 0,
        };
        load_archive_file(&mut ctx, ALIAS, path.clone());
        next_done(&mut rx).await.apply(&mut ctx);

        let text = ctx.view_cache[ALIAS].archive_file_content.as_deref();
        assert_eq!(text, Some(browser::read_md_file(&path).as_str()));
        assert!(text.is_some_and(|text| text.contains("UTF-8")), "{text:?}");
    }

    #[tokio::test]
    async fn a_file_that_arrives_late_does_not_replace_the_one_shown() {
        let (mut ctx, planning, _dir) = project();
        let mut rx = connect(&mut ctx);
        open_docs_file(&mut ctx, ALIAS, file(&planning, "one.md"));
        let first = next_done(&mut rx).await;
        assert_eq!(ctx.view_cache[ALIAS].browser_file_content, None, "loading");
        open_docs_file(&mut ctx, ALIAS, file(&planning, "docs/two.md"));
        let second = next_done(&mut rx).await;

        first.apply(&mut ctx);
        assert_eq!(ctx.view_cache[ALIAS].browser_file_content, None);
        second.apply(&mut ctx);
        let shown = ctx.view_cache[ALIAS].browser_file_content.as_deref();
        assert_eq!(shown, Some("second"));
    }

    #[tokio::test]
    async fn a_directory_that_arrives_late_does_not_close_an_open_file() {
        let (mut ctx, planning, _dir) = project();
        let mut rx = connect(&mut ctx);
        open_docs_dir(&mut ctx, ALIAS, planning.join("docs"));
        let listing = next_done(&mut rx).await;
        open_docs_file(&mut ctx, ALIAS, file(&planning, "one.md"));
        next_done(&mut rx).await.apply(&mut ctx);
        listing.apply(&mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        assert_eq!(cache.browser_depth, BrowserDepth::View);
        assert_eq!(cache.browser_current_dir, Some(planning));
        assert_eq!(cache.browser_file_content.as_deref(), Some("first"));
    }

    #[tokio::test]
    async fn an_answer_read_at_the_old_path_is_dropped() {
        let (mut ctx, planning, _dir) = project();
        let state = crate::state_reader::parse_project_state(&planning);
        ctx.project_states.insert(ALIAS.to_string(), state);
        ctx.view_cache.clear();
        let mut rx = connect(&mut ctx);
        let mut late = Vec::new();
        open_docs(&mut ctx, ALIAS);
        late.push(next_done(&mut rx).await);
        open_docs_file(&mut ctx, ALIAS, file(&planning, "one.md"));
        late.push(next_done(&mut rx).await);
        load_backlog(&mut ctx, ALIAS);
        late.push(next_done(&mut rx).await);
        open_settings_with(&mut ctx, ALIAS, None, Some("Config reloaded"));
        late.push(next_done(&mut rx).await);

        let elsewhere = tempfile::tempdir().unwrap();
        let there = elsewhere.path().join(".planning");
        std::fs::create_dir(&there).unwrap();
        std::fs::write(there.join("config.json"), r#"{"mode":"interactive"}"#).unwrap();
        let mut fresh = ctx.config.clone();
        fresh.projects.get_mut(ALIAS).unwrap().path = elsewhere.path().to_path_buf();
        ctx.adopt_config(fresh);
        let cache = ctx.view_cache.entry(ALIAS.to_string()).or_default();
        // As when the same file is asked for again and the backlog is being read.
        cache.browser_depth = BrowserDepth::View;
        cache.browser_file_path = Some(planning.join("one.md"));
        cache.loading_backlog = true;

        for answer in late {
            answer.apply(&mut ctx);
            let cache = &ctx.view_cache[ALIAS];
            assert_eq!(cache.browser_current_dir, None);
            assert!(cache.browser_entries.is_empty());
            assert_eq!(cache.browser_file_content, None);
            assert!(cache.backlog_items.is_empty() && cache.loading_backlog);
            assert!(cache.defaults_config.is_none());
            assert!(ctx.status_message.is_none(), "{:?}", ctx.status_message);
        }

        open_settings_with(&mut ctx, ALIAS, None, Some("Config reloaded"));
        next_done(&mut rx).await.apply(&mut ctx);
        let config = ctx.view_cache[ALIAS].defaults_config.as_ref().unwrap();
        assert_eq!(config.mode, "interactive");
        assert_eq!(ctx.status_message.as_ref().unwrap().0, "Config reloaded");
    }

    #[test]
    fn a_project_that_was_removed_gets_no_new_cache() {
        let (mut ctx, _planning, _dir) = project();
        ctx.view_cache.clear();
        fill(&mut ctx, ALIAS, FILE, || (), |_, ()| panic!("filled"));
        assert!(ctx.view_cache.is_empty());
    }

    /// A reload that comes in while a row is being edited: the editor stays on its key.
    #[tokio::test]
    async fn reloading_the_settings_keeps_the_cursor_on_its_row() {
        let (mut ctx, planning, _dir) = project();
        open_settings(&mut ctx, ALIAS, None);
        let config = ctx.view_cache[ALIAS].defaults_config.as_ref().unwrap();
        assert_eq!(config.mode, "yolo");

        let mut rx = connect(&mut ctx);
        std::fs::write(planning.join("config.json"), r#"{"mode":"interactive"}"#).unwrap();
        open_settings(&mut ctx, ALIAS, Some("Config reloaded"));
        assert!(ctx.background.is_running(CONFIG));
        ctx.view_cache.get_mut(ALIAS).unwrap().defaults_selected = 3;
        next_done(&mut rx).await.apply(&mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        let config = cache.defaults_config.as_ref().unwrap();
        assert_eq!(config.mode, "interactive");
        assert_eq!(cache.defaults_selected, 3);
        assert_eq!(ctx.status_message.as_ref().unwrap().0, "Config reloaded");
    }

    const TRAILING_COMMA: &str = "{\n  \"mode\": \"yolo\",\n}\n";

    #[tokio::test]
    async fn a_config_that_does_not_parse_gives_its_reason_in_both_scopes() {
        let (mut ctx, planning, dir) = project();
        let global = dir.path().join("defaults.json");
        let load = |ctx: &mut AppContext| {
            open_settings_with(ctx, ALIAS, Some(global.clone()), None);
        };
        std::fs::write(planning.join("config.json"), TRAILING_COMMA).unwrap();
        std::fs::write(&global, TRAILING_COMMA).unwrap();
        load(&mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        assert!(cache.defaults_config.is_none() && cache.defaults_user_config.is_none());
        let reasons = [
            &cache.defaults_config_error,
            &cache.defaults_user_config_error,
        ];
        for reason in reasons {
            let reason = reason.as_deref().expect("a reason");
            assert!(reason.contains("does not parse"), "{reason}");
        }

        std::fs::write(planning.join("config.json"), r#"{"mode":"yolo"}"#).unwrap();
        std::fs::write(&global, r#"{"mode":"interactive"}"#).unwrap();
        load(&mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        assert_eq!(cache.defaults_config.as_ref().unwrap().mode, "yolo");
        let user = cache.defaults_user_config.as_ref().unwrap();
        assert_eq!(user.mode, "interactive");
        assert_eq!(cache.defaults_config_error, None);
        assert_eq!(cache.defaults_user_config_error, None);
    }

    #[test]
    fn a_reload_of_a_broken_config_says_why() {
        use crate::ui::screens::DefaultsEditTarget::{Global, Project};
        let (mut ctx, planning, dir) = project();
        let global = dir.path().join("defaults.json");
        let project_file = planning.join("config.json");
        for (scope, file, name) in [
            (Project, &project_file, ".planning/config.json"),
            (Global, &global, "$GSD_HOME/.gsd/defaults.json"),
        ] {
            let load = |ctx: &mut AppContext, done| {
                ctx.status_message = None;
                open_settings_with(ctx, ALIAS, Some(global.clone()), done);
                ctx.status_message.take().map(|(text, _)| text)
            };
            ctx.view_cache.get_mut(ALIAS).unwrap().defaults_edit_target = scope;
            std::fs::write(file, TRAILING_COMMA).unwrap();
            let status = load(&mut ctx, Some("Config reloaded")).expect("a status");
            assert!(status.starts_with(name), "{status}");
            assert!(status.contains("does not parse"), "{status}");
            assert!(status.contains("line 3"), "{status}");
            assert_eq!(load(&mut ctx, None), None, "arriving on the tab");

            std::fs::write(file, r#"{"mode":"yolo"}"#).unwrap();
            let status = load(&mut ctx, Some("Config reloaded"));
            assert_eq!(status.as_deref(), Some("Config reloaded"));
        }

        // The other file has its own scope to complain in.
        ctx.view_cache.get_mut(ALIAS).unwrap().defaults_edit_target = Project;
        std::fs::write(&global, TRAILING_COMMA).unwrap();
        open_settings_with(&mut ctx, ALIAS, Some(global), Some("Config reloaded"));
        assert_eq!(ctx.status_message.as_ref().unwrap().0, "Config reloaded");
    }

    #[tokio::test]
    async fn a_broken_global_file_replaces_the_empty_config_made_while_it_was_read() {
        let (mut ctx, _planning, dir) = project();
        let global = dir.path().join("defaults.json");
        std::fs::write(&global, TRAILING_COMMA).unwrap();
        let mut rx = connect(&mut ctx);
        open_settings_with(&mut ctx, ALIAS, Some(global), None);
        let answer = next_done(&mut rx).await;
        let cache = ctx.view_cache.get_mut(ALIAS).unwrap();
        super::super::detail::select_global_scope(cache);
        assert!(cache.defaults_user_config.is_some());
        answer.apply(&mut ctx);
        let cache = &ctx.view_cache[ALIAS];
        assert!(cache.defaults_user_config.is_none());
        assert!(cache.defaults_user_config_error.is_some());
    }

    #[tokio::test]
    async fn an_absent_global_file_stays_editable_after_a_reload() {
        let (mut ctx, _planning, dir) = project();
        let global = dir.path().join("defaults.json");
        let cache = ctx.view_cache.get_mut(ALIAS).unwrap();
        super::super::detail::select_global_scope(cache);
        for load in 1..=2 {
            open_settings_with(&mut ctx, ALIAS, Some(global.clone()), None);
            let cache = &ctx.view_cache[ALIAS];
            assert!(cache.defaults_user_config.is_some(), "load {load}");
            assert_eq!(cache.defaults_user_config_error, None);
        }
    }
}
