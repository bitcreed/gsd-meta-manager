//! An answer of the background may open or do something only where the user asked for it.
//!
//! He goes on while the work runs. A question that opens late would take the keys he types
//! for something else, and an editor would open over it. `src/background.rs` has the rule
//! ("Late answers"). This test keeps the list of all answers: [`REQUESTS`] for the jobs, and
//! [`OPENERS`] for the places of the app that open a screen or the editor by themselves.
//!
//! It is a lint, not a proof. It reads the text of a request with its answer and nothing
//! behind the functions they call. An answer whose act is hidden in a function has to be
//! listed for what it does; the run that `t` on the Backlog tab starts is one.

#[path = "common/source.rs"]
mod source;

use source::{blank_literals, closing, find_all, functions, is_word, sources, without_tests};
use std::ops::Range;

/// What the answer of a request does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Answer {
    /// It opens a screen or does something. Its job has `answers_in_place`, so a late one is
    /// dropped as a whole.
    InPlace,
    /// It is applied late as well, and asks this before the part that moves or fills
    /// something.
    Checks(&'static str),
    /// It fills caches or says how something ended, wherever the user is. With the reason.
    Reports(&'static str),
}
use Answer::{Checks, InPlace, Reports};

/// File, function, job and answer. No job where the function gets it as an argument.
type Row = (&'static str, &'static str, &'static str, Answer);

/// Every request for background work.
const REQUESTS: &[Row] = &[
    (
        "src/app.rs",
        "refresh_after_editor",
        "REREAD",
        Reports("the text of an open file"),
    ),
    (
        "src/app.rs",
        "reload_config_if_changed",
        "RELOAD",
        Reports("the registry as it is on disk"),
    ),
    (
        "src/app.rs",
        "auto_register_new_sessions_using",
        "REGISTER",
        Reports("the registry, and which project is new"),
    ),
    (
        "src/app.rs",
        "update",
        "REGISTER",
        Checks("answer_is_late()"),
    ),
    (
        "src/startup.rs",
        "on_worktrees_pruned",
        "PRUNE",
        Reports("the registry without the removed entries"),
    ),
    (
        "src/ui/screens/add_project.rs",
        "do_add_project",
        "ADD",
        Checks("answer_is_late()"),
    ),
    (
        "src/ui/screens/config_apply_confirm.rs",
        "open",
        "LOOK",
        InPlace,
    ),
    (
        "src/ui/screens/config_apply_confirm.rs",
        "apply",
        "APPLY",
        Reports("how the confirmed change ended"),
    ),
    (
        "src/ui/screens/create_project.rs",
        "handle_path_key",
        "LOOK",
        Reports("nothing, the job stores what the popup shows"),
    ),
    (
        "src/ui/screens/delete_confirm.rs",
        "do_remove_project",
        "REMOVE",
        Reports("how the confirmed removal ended"),
    ),
    (
        "src/ui/screens/detail.rs",
        "waves_edit",
        "FIND_FILE",
        InPlace,
    ),
    (
        "src/ui/screens/detail.rs",
        "handle_owner_block_key",
        "",
        Reports("the key itself, the job is in session_open.rs"),
    ),
    (
        "src/ui/screens/detail.rs",
        "handle_key",
        "BACKLOG_SPEC",
        InPlace,
    ),
    (
        "src/ui/screens/detail.rs",
        "handle_key",
        "FIND_FILE",
        InPlace,
    ),
    (
        "src/ui/screens/detail.rs",
        "persist_active_config",
        "SAVE_CONFIG",
        Reports("how the save ended, and the config as saved"),
    ),
    (
        "src/ui/screens/driver_confirm.rs",
        "do_toggle_opt_in",
        "TOGGLE",
        Reports("how the confirmed change ended"),
    ),
    (
        "src/ui/screens/enqueue.rs",
        "suggest",
        "SUGGEST",
        Checks("ctx.input_buffer == field"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "fill",
        "",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "load_backlog",
        "BACKLOG",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "load_backlog_item",
        "BACKLOG_ITEM",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "open_docs",
        "DOCS",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "open_docs_dir",
        "DOCS",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "open_docs_file",
        "FILE",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "load_archive_file",
        "FILE",
        Reports("the cache of the project"),
    ),
    (
        "src/ui/screens/file_views.rs",
        "open_settings_with",
        "CONFIG",
        Reports("the cache of the project, and that it was read"),
    ),
    (
        "src/ui/screens/inbox.rs",
        "handle_key",
        "",
        Reports("the key itself, the job is in session_open.rs"),
    ),
    (
        "src/ui/screens/mod.rs",
        "update_registry",
        "",
        Reports("the registry; what the caller adds is in the caller's row"),
    ),
    (
        "src/ui/screens/owner_actions.rs",
        "view_file",
        "READ_FILE",
        InPlace,
    ),
    (
        "src/ui/screens/owner_actions.rs",
        "copy",
        "FIND_TOOL",
        InPlace,
    ),
    (
        "src/ui/screens/owner_actions.rs",
        "ack_open",
        "PREPARE",
        InPlace,
    ),
    (
        "src/ui/screens/owner_settle.rs",
        "settle_open",
        "PREPARE",
        InPlace,
    ),
    (
        "src/ui/screens/owner_settle.rs",
        "launch_and_track",
        "SETTLE",
        Reports("how the confirmed launch ended"),
    ),
    (
        "src/ui/screens/queue_edit.rs",
        "edit_queue",
        "EDIT",
        Reports("how the edit ended, and the queue as it is on disk"),
    ),
    (
        "src/ui/screens/session_open.rs",
        "report",
        "",
        Reports("what the job did right after the key"),
    ),
    (
        "src/ui/screens/settle_pending.rs",
        "on_refresh",
        "LOOK",
        Reports("the badges of settled rows"),
    ),
    ("src/ui/screens/settle_popup.rs", "open", "LIST", InPlace),
    (
        "src/ui/screens/text_prompt.rs",
        "complete_path",
        "COMPLETE",
        Checks("ctx.input_buffer != typed"),
    ),
];

/// Why the app itself may open or close a screen, or ask for the editor, in one place.
#[derive(Clone, Copy)]
enum Opens {
    /// An answer of the background. This check stands in front of it.
    After(&'static str),
    /// It is no answer. With the reason.
    Asked(&'static str),
}
use Opens::{After, Asked};

const OPENERS: &[(&str, &str, Opens)] = &[
    (
        "give_answer_back",
        "open_screen(",
        After("run_is_on_screen("),
    ),
    ("finish_edit", "open_screen(", After("run_is_on_screen(")),
    (
        "finish_new_run_check",
        "open_screen(",
        After("run_is_on_screen("),
    ),
    (
        "finish_new_run",
        "close_screen(",
        After("waits_for_new_run("),
    ),
    (
        "Action::DriverEditReady",
        "pending_editor = ",
        After("run_is_on_screen("),
    ),
    (
        "Action::DriverEditStale",
        "open_screen(",
        After("run_is_on_screen("),
    ),
    (
        "Action::OneoffDiffExported",
        "pending_editor = ",
        After("shows_merge_diff("),
    ),
    (
        "request_edit",
        "pending_editor = ",
        Asked("the key asks for a text that is ready"),
    ),
    (
        "refuse_new_run",
        "close_screen(",
        Asked("the key is refused before any work starts"),
    ),
    (
        "open_oneoff_viewer",
        "open_screen(",
        Asked("the key asks for it, and it waits for nothing"),
    ),
    (
        "process_screen_action",
        "open_screen(",
        Asked("a key returned it, or `Done::apply` let it through"),
    ),
    (
        "process_screen_action",
        "close_screen(",
        Asked("a key returned it, or `Done::apply` let it through"),
    ),
    (
        "process_screen_action",
        "pending_editor = ",
        Asked("a key returned it, or `Done::apply` let it through"),
    ),
    (
        "open_screen",
        "screen_stack.push(",
        Asked("the function the others call"),
    ),
    (
        "close_screen",
        "screen_stack.pop(",
        Asked("the function the others call"),
    ),
];

/// What the app does by itself.
const OPENING: &[&str] = &[
    "open_screen(",
    "close_screen(",
    "pending_editor = ",
    "screen_stack.push(",
    "screen_stack.pop(",
];

/// What an answer that only reports must not contain, beside the actions that open, close or
/// do something.
const ACTING: &[&str] = &[
    "dispatch(",
    "event_tx",
    "start_copy(",
    "start_native_copy(",
    ".select(",
    "pending_editor",
    "open_screen(",
];

const RULE: &str = "An answer may come when the user is at something else. In `REQUESTS`, say \
     what this one does:\n\
     InPlace: it opens a screen or does something. Give its job `answers_in_place`.\n\
     Checks: it is applied late as well, but a part of it asks `answer_is_late()` first.\n\
     Reports: it fills caches or says how something ended, and nothing else.";

/// A source file as the guard reads it.
struct Code {
    file: String,
    code: String,
    functions: Vec<(String, Range<usize>)>,
}

impl Code {
    fn new(file: &str, source: &str) -> Self {
        let code = without_tests(blank_literals(source));
        Self {
            file: file.to_owned(),
            functions: functions(&code),
            code,
        }
    }

    /// The innermost function around `at`.
    fn around(&self, at: usize) -> Option<&(String, Range<usize>)> {
        let inside = self.functions.iter().filter(|(_, body)| body.contains(&at));
        inside.max_by_key(|(_, body)| body.start)
    }

    fn line(&self, at: usize) -> usize {
        self.code[..at].matches('\n').count() + 1
    }

    /// The definition of the constant `job`: the one in the function around `at`, else the
    /// one of the file.
    fn definition(&self, job: &str, at: usize) -> Option<&str> {
        let own = self.around(at).map(|(_, body)| body.clone());
        let mut found = find_all(&self.code, &format!("const {job}: Job"));
        found.retain(|at| {
            let of = self.around(*at).map(|(_, body)| body);
            of.is_none() || of == own.as_ref()
        });
        let at = found
            .into_iter()
            .max_by_key(|at| self.around(*at).is_some())?;
        let end = self.code[at..].find(';')?;
        Some(&self.code[at..at + end])
    }
}

/// The files with code that runs on the UI thread and asks for background work.
fn the_ui() -> Vec<Code> {
    sources(&["src/app.rs", "src/loader.rs", "src/startup.rs", "src/ui"])
        .into_iter()
        // Compiled for tests only.
        .filter(|(file, _)| !file.ends_with("render_escape_guard.rs"))
        .map(|(file, source)| Code::new(&file, &source))
        .collect()
}

struct Request<'a> {
    of: &'a Code,
    function: &'a str,
    job: &'a str,
    at: usize,
    /// The call with the work and the answer.
    text: &'a str,
}

impl Request<'_> {
    fn is(&self, (file, function, job, _): &Row) -> bool {
        self.of.file == *file && self.function == *function && self.job == *job
    }

    fn place(&self) -> String {
        let (file, line) = (&self.of.file, self.of.line(self.at));
        format!("{file}:{line} in {}, job {:?}", self.function, self.job)
    }

    /// Where the call does something that a late answer must not.
    fn acts(&self) -> Option<(usize, &str)> {
        let harmless = ["ScreenAction::None", "ScreenAction::SetStatusMessage"];
        let actions = find_all(self.text, "ScreenAction::")
            .into_iter()
            .filter(|&at| {
                !harmless
                    .iter()
                    .any(|name| self.text[at..].starts_with(name))
            });
        let calls = ACTING.iter().flat_map(|name| find_all(self.text, name));
        let first = actions.chain(calls).min()?;
        Some((first, self.text[first..].lines().next().unwrap_or_default()))
    }
}

/// The calls that ask for background work.
fn requests(files: &[Code]) -> Vec<Request<'_>> {
    let mut found = Vec::new();
    for of in files {
        for name in ["run_in_background(", "update_registry(", "fill("] {
            for at in find_all(&of.code, name) {
                if of.code[..at].ends_with("fn ") {
                    continue;
                }
                let Some((function, _)) = of.around(at) else {
                    continue;
                };
                let text = &of.code[at..closing(&of.code, at + name.len() - 1)];
                let before = &text[name.len()..text.find('|').unwrap_or(text.len())];
                let mut words = before.split(|c: char| !c.is_ascii() || !is_word(c as u8));
                let constant = |word: &&str| {
                    word.len() > 1 && !word.contains(|c: char| c.is_ascii_lowercase())
                };
                found.push(Request {
                    of,
                    function,
                    job: words.find(constant).unwrap_or_default(),
                    at,
                    text,
                });
            }
        }
    }
    found
}

/// The requests without a row and the rows without a request.
fn unlisted(files: &[Code], rows: &[Row]) -> Vec<String> {
    let made = requests(files);
    let mut wrong = Vec::new();
    for request in &made {
        let same = made.iter().filter(|other| {
            (&other.of.file, other.function, other.job)
                == (&request.of.file, request.function, request.job)
        });
        let listed = rows.iter().filter(|row| request.is(row)).count();
        if same.count() != listed {
            wrong.push(format!("{} is listed {listed} times", request.place()));
        }
    }
    for row in rows {
        if !made.iter().any(|request| request.is(row)) {
            wrong.push(format!("{} in {}, job {:?} is gone", row.1, row.0, row.2));
        }
    }
    wrong
}

/// The requests whose code does not do what their row says.
fn unbound(files: &[Code], rows: &[Row]) -> Vec<String> {
    const BUILDER: &str = "answers_in_place(";
    let mut wrong = Vec::new();
    for request in requests(files) {
        let Some((.., answer)) = rows.iter().find(|row| request.is(row)) else {
            continue;
        };
        let place = request.place();
        let job = request.of.definition(request.job, request.at);
        let bound = job.is_some_and(|job| job.contains(BUILDER));
        if (*answer == InPlace) != bound {
            wrong.push(match bound {
                true => format!("{place} has `answers_in_place` and is listed as {answer:?}"),
                false => format!("{place} acts, and its job has no `answers_in_place`"),
            });
        }
        let acts = request.acts();
        match answer {
            InPlace => {}
            Checks(check) => {
                let checked = request.text.find(check);
                let late = |(acts, _)| checked.is_some_and(|checked| acts < checked);
                if checked.is_none() || acts.is_some_and(late) {
                    wrong.push(format!("{place} acts before it asks `{check}`"));
                }
            }
            Reports(_) => {
                if let Some((_, what)) = acts {
                    wrong.push(format!("{place} is listed as reporting only: {what}"));
                }
            }
        }
    }
    // Every other use is one this test does not read.
    let uses: usize = files
        .iter()
        .map(|of| of.code.matches(BUILDER).count())
        .sum();
    let mut jobs: Vec<_> = requests(files)
        .iter()
        .filter_map(|request| request.of.definition(request.job, request.at))
        .filter(|job| job.contains(BUILDER))
        .map(str::as_ptr)
        .collect();
    jobs.sort();
    jobs.dedup();
    if uses != jobs.len() {
        wrong.push(format!(
            "{uses} jobs have `answers_in_place`, and {} are in `REQUESTS`",
            jobs.len()
        ));
    }
    wrong
}

/// The places that open or close a screen, or ask for the editor, without a row or without
/// the check of their row, and the rows without a place.
fn unchecked(files: &[Code], rows: &[(&str, &str, Opens)]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut seen = Vec::new();
    for of in files {
        for what in OPENING {
            for at in find_all(&of.code, what) {
                if of.code[..at].ends_with("fn ") {
                    continue;
                }
                let Some((function, body)) = of.around(at) else {
                    continue;
                };
                let (place, start) = match function.as_str() {
                    "update" => arm(&of.code, body.start, at),
                    _ => (function.clone(), body.start),
                };
                let line = format!("{}:{} in {place}: {what}", of.file, of.line(at));
                let row = rows.iter().find(|row| (row.0, row.1) == (&place, what));
                match row {
                    None => wrong.push(format!("{line} is not listed")),
                    Some((.., After(check))) if !of.code[start..at].contains(check) => {
                        wrong.push(format!("{line} without `{check}` in front of it"));
                    }
                    Some(_) => {}
                }
                seen.push((place, *what));
            }
        }
    }
    for (place, what, _) in rows {
        if !seen
            .iter()
            .any(|(p, w)| (p.as_str(), *w) == (*place, *what))
        {
            wrong.push(format!("{place} has no {what} any more"));
        }
    }
    wrong
}

/// The arm of the big match in `update` that `at` stands in, and where it starts. The arms
/// are the lines that begin with an action, one step deeper than the match.
fn arm(code: &str, from: usize, at: usize) -> (String, usize) {
    let starts = find_all(&code[from..at], "Action::")
        .into_iter()
        .map(|found| from + found)
        .filter(|&found| {
            let line = code[..found].rfind('\n').map_or(0, |end| end + 1);
            code[line..found] == *"            "
        });
    let start = starts.max().unwrap_or(from);
    let name = code[start + "Action::".len()..].split(|c: char| !c.is_ascii_alphanumeric());
    let name = name.into_iter().next().unwrap_or_default();
    (format!("Action::{name}"), start)
}

#[test]
fn every_request_for_background_work_says_what_its_answer_does() {
    let files = the_ui();
    let wrong = unlisted(&files, REQUESTS);
    assert!(wrong.is_empty(), "{RULE}\n\n{}", wrong.join("\n"));
    for (file, function, job, answer) in REQUESTS {
        let (Checks(text) | Reports(text)) = answer else {
            continue;
        };
        assert!(!text.is_empty(), "{file} {function} {job}: say why");
    }
}

#[test]
fn an_answer_that_opens_or_acts_is_bound_to_its_place() {
    let wrong = unbound(&the_ui(), REQUESTS);
    assert!(wrong.is_empty(), "{RULE}\n\n{}", wrong.join("\n"));
}

#[test]
fn every_screen_the_app_opens_by_itself_checks_the_place() {
    let files: Vec<Code> = the_ui()
        .into_iter()
        .filter(|of| !of.file.starts_with("src/ui/"))
        .collect();
    let wrong = unchecked(&files, OPENERS);
    assert!(
        wrong.is_empty(),
        "The user may be at something else when an answer comes: ask first whether he is \
         still there, and list the place with its check in `OPENERS`.\n\n{}",
        wrong.join("\n")
    );
    for (place, what, opens) in OPENERS {
        let (After(text) | Asked(text)) = opens;
        assert!(!text.is_empty(), "{place} {what}: say why");
    }
}

#[test]
fn the_guard_reports_planted_answers() {
    let source = r#"
        const ASK: Job = Job::read("ask").answers_in_place("Asking");
        const LOOSE: Job = Job::read("loose");
        fn asks(ctx: &mut AppContext) {
            ctx.run_in_background(ASK, || Box::new(|_| ScreenAction::Pop));
        }
        fn loose(ctx: &mut AppContext) {
            ctx.run_in_background(LOOSE, || Box::new(|_| ScreenAction::Pop));
        }
        fn nobody_knows(ctx: &mut AppContext) {
            ctx.run_in_background(LOOSE, || Box::new(|_| ScreenAction::None));
        }
        fn pushes(ctx: &mut AppContext) {
            // ScreenAction::Pop in a comment
            ctx.run_in_background(LOOSE, || Box::new(move |_| {
                if nothing { return ScreenAction::None; }
                ScreenAction::Push(Box::new(Screen))
            }));
        }
        fn sends(ctx: &mut AppContext) {
            ctx.update_registry(LOOSE, change, |ctx, ()| { ctx.dispatch(Action::Go); done() });
        }
        fn asks_too_late(ctx: &mut AppContext) {
            fill(ctx, LOOSE, read, |ctx| {
                ctx.table_state.select(Some(0));
                if ctx.background.answer_is_late() { return; }
            });
        }
        fn asks_in_time(ctx: &mut AppContext) {
            ctx.run_in_background(LOOSE, || Box::new(|ctx| {
                if ctx.background.answer_is_late() { return ScreenAction::None; }
                ScreenAction::Pop
            }));
        }
        fn reports(ctx: &mut AppContext) {
            const ASK: Job = Job::read("another one");
            ctx.run_in_background(ASK, || Box::new(|_| ScreenAction::None));
        }
        #[cfg(test)]
        fn of_a_test(ctx: &mut AppContext) { ctx.run_in_background(LOOSE, work); }
    "#;
    let files = [Code::new("x.rs", source)];
    let rows: &[Row] = &[
        ("x.rs", "asks", "ASK", InPlace),
        ("x.rs", "loose", "LOOSE", InPlace),
        ("x.rs", "pushes", "LOOSE", Reports("so it says")),
        ("x.rs", "sends", "LOOSE", Reports("so it says")),
        ("x.rs", "asks_too_late", "LOOSE", Checks("answer_is_late()")),
        ("x.rs", "asks_in_time", "LOOSE", Checks("answer_is_late()")),
        ("x.rs", "reports", "ASK", Reports("it does")),
        ("x.rs", "removed", "LOOSE", Reports("it did")),
    ];
    assert_eq!(
        unlisted(&files, rows),
        [
            "x.rs:11 in nobody_knows, job \"LOOSE\" is listed 0 times",
            "removed in x.rs, job \"LOOSE\" is gone",
        ]
    );
    assert_eq!(
        unbound(&files, rows),
        [
            "x.rs:8 in loose, job \"LOOSE\" acts, and its job has no `answers_in_place`",
            "x.rs:15 in pushes, job \"LOOSE\" is listed as reporting only: \
             ScreenAction::Push(Box::new(Screen))",
            "x.rs:21 in sends, job \"LOOSE\" is listed as reporting only: \
             dispatch(Action::Go); done() })",
            "x.rs:24 in asks_too_late, job \"LOOSE\" acts before it asks `answer_is_late()`",
        ]
    );
    let reporting: &[Row] = &[("x.rs", "asks", "ASK", Reports("so it says"))];
    let wrong = unbound(&files, reporting);
    assert!(wrong[0].contains("is listed as Reports"), "{wrong:?}");

    // As rustfmt leaves it: the arms of the match stand at twelve spaces.
    let app = r#"
    fn finish(&mut self) {
        if self.is_there() {
            self.open_screen(one);
        }
    }
    fn careless(&mut self) {
        self.open_screen(one);
        if self.is_there() {}
    }
    fn update(&mut self, action: Action) {
        match action {
            Action::Checked => {
                if self.is_there() {
                    let _ = tx.send(Action::Other);
                    self.pending_editor = Some(path);
                }
            }
            Action::Unchecked { path } => {
                self.pending_editor = Some(path);
            }
            Action::New => self.close_screen(),
        }
    }
    "#;
    let files = [Code::new("app.rs", app)];
    let rows = [
        ("finish", "open_screen(", After("is_there(")),
        ("careless", "open_screen(", After("is_there(")),
        ("Action::Checked", "pending_editor = ", After("is_there(")),
        ("Action::Unchecked", "pending_editor = ", After("is_there(")),
        ("removed", "open_screen(", Asked("the key")),
    ];
    assert_eq!(
        unchecked(&files, &rows),
        [
            "app.rs:8 in careless: open_screen( without `is_there(` in front of it",
            "app.rs:22 in Action::New: close_screen( is not listed",
            "app.rs:20 in Action::Unchecked: pending_editor =  without `is_there(` in front of it",
            "removed has no open_screen( any more",
        ]
    );
}
