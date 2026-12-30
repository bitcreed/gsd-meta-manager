//! Going to a running session and opening a new one, off the UI thread.
//!
//! Both ask tmux or herdr, which are child processes, and opening one first looks for a
//! terminal program, which is several more. The answer is the status line.

use super::inbox::InboxKey;
use super::{normal, AppContext, ScreenAction};
use crate::background::Job;
use crate::session_detector::ClaudeSession;
use std::time::Instant;

const SWITCH: Job = Job::act("switch to session").one_at_a_time("Still switching to a session");
const OPEN: Job = Job::act("open session").one_at_a_time("Still opening a session");

/// Go to the pane or tab of `session`, the running session of `alias`, or say that there
/// is none.
pub(super) fn focus_session(
    ctx: &mut AppContext,
    session: Option<ClaudeSession>,
    alias: &str,
) -> ScreenAction {
    let Some(session) = session else {
        say(ctx, normal::no_active_session_status(alias));
        return ScreenAction::None;
    };
    let alias = alias.to_string();
    report(ctx, SWITCH, move || {
        (crate::multiplexer::focus_message(&session, &alias), None)
    })
}

/// Run `open`, which opens a session and says what happened. A second request is refused
/// until the first has answered, so an impatient second key press opens no second
/// terminal.
pub(super) fn open_session(
    ctx: &mut AppContext,
    open: impl FnOnce() -> String + Send + 'static,
) -> ScreenAction {
    report(ctx, OPEN, || (open(), None))
}

/// [`open_session`] for the command of `row`. `launch` returns the status line and whether
/// a new session started; if one did, `ctx.recent_launches` holds the row back from the
/// answer on.
pub(super) fn launch_row(
    ctx: &mut AppContext,
    row: InboxKey,
    launch: impl FnOnce() -> (String, bool) + Send + 'static,
) -> ScreenAction {
    report(ctx, OPEN, move || {
        let (message, started) = launch();
        (message, started.then_some(row))
    })
}

/// Whether `status`, the answer of `multiplexer::launch`, says that a session started: it
/// is the `success` line or names the GUI terminal that was opened instead.
pub(super) fn launch_started(status: &str, success: &str) -> bool {
    status == success || status.contains("opened in")
}

/// Run `work` as `job`. It returns the status line and the row whose command it launched.
fn report(
    ctx: &mut AppContext,
    job: Job,
    work: impl FnOnce() -> (String, Option<InboxKey>) + Send + 'static,
) -> ScreenAction {
    ctx.run_in_background(job, move || {
        let (message, launched) = work();
        Box::new(move |ctx| {
            if let Some(row) = launched {
                ctx.recent_launches.record(row, Instant::now());
            }
            say(ctx, message);
            ScreenAction::None
        })
    })
}

fn say(ctx: &mut AppContext, message: String) {
    ctx.status_message = Some((message, Instant::now()));
    ctx.needs_redraw = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::background::testing::{connect, next_done};
    use std::sync::mpsc;

    fn status(ctx: &AppContext) -> Option<&str> {
        ctx.status_message.as_ref().map(|(text, _)| text.as_str())
    }

    #[tokio::test]
    async fn a_second_key_press_opens_no_second_session() {
        let mut ctx = App::new_for_test().ctx;
        let mut rx = connect(&mut ctx);
        let (answer, gate) = mpsc::channel::<()>();
        let first = open_session(&mut ctx, move || {
            gate.recv().unwrap();
            "opened".to_string()
        });
        assert!(matches!(first, ScreenAction::None));
        assert_eq!(status(&ctx), None, "nothing is claimed before the answer");

        let second = open_session(&mut ctx, || panic!("opened a second session"));
        assert!(
            matches!(&second, ScreenAction::SetStatusMessage(text) if text.starts_with("Still"))
        );

        answer.send(()).unwrap();
        next_done(&mut rx).await.apply(&mut ctx);
        assert_eq!(status(&ctx), Some("opened"));
    }

    #[test]
    fn without_a_session_the_status_says_so() {
        let mut ctx = App::new_for_test().ctx;
        focus_session(&mut ctx, None, "alpha");
        assert_eq!(
            status(&ctx),
            Some(normal::no_active_session_status("alpha").as_str())
        );
    }
}
