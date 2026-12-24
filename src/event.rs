use gsd_meta_manager::action::Action;
use gsd_meta_manager::input::{CrosstermSource, InputMsg, InputReader, StaleGate};
use gsd_meta_manager::main_loop::Sources;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

/// The channels the main loop serves (`gsd_meta_manager::main_loop::pump` has the
/// order). Input and ticks do not go through `tx`: a key must not queue behind
/// background work, and ticks must not pile up during a stall.
pub struct EventBus {
    pub rx: mpsc::UnboundedReceiver<Action>,
    pub tx: mpsc::UnboundedSender<Action>,
    input_tx: mpsc::UnboundedSender<InputMsg>,
    input_rx: mpsc::UnboundedReceiver<InputMsg>,
    tick_tx: mpsc::Sender<()>,
    tick_rx: mpsc::Receiver<()>,
}

impl EventBus {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (tick_tx, tick_rx) = mpsc::channel(1);
        Self {
            rx,
            tx,
            input_tx,
            input_rx,
            tick_tx,
            tick_rx,
        }
    }

    /// Start the app-owned tty reader (see `gsd_meta_manager::input`). The
    /// returned handle suspends it around interactive shell-outs.
    pub fn spawn_input_reader(&self) -> std::io::Result<InputReader> {
        InputReader::spawn(CrosstermSource::from_stdin(), self.input_tx.clone())
    }

    /// Report a SIGHUP, which is how the system says that the terminal is gone, as a
    /// lost terminal. It replaces the signal's default action, so it also starts the
    /// time limit on the way out.
    #[cfg(unix)]
    pub fn spawn_hang_up_listener(&self) {
        use tokio::signal::unix::{signal, SignalKind};
        let tx = self.input_tx.clone();
        let mut hang_up = match signal(SignalKind::hangup()) {
            Ok(stream) => stream,
            Err(e) => {
                tracing::warn!("cannot listen for SIGHUP: {e}");
                return;
            }
        };
        tokio::spawn(async move {
            if hang_up.recv().await.is_some() {
                crate::tui::limit_exit();
                let _ = tx.send(InputMsg::TerminalLost("SIGHUP".to_string()));
            }
        });
    }

    /// Turn a SIGTERM into Ctrl-C, which quits in every mode and is never dropped as
    /// stale: the loop ends, the terminal is restored and pending writes are finished.
    ///
    /// The signal's default action is gone from here on. While an editor is open the
    /// loop waits for it, so the signal takes effect when the editor closes. While the
    /// app finishes its writes, a second signal ends it at once
    /// ([`crate::tui::stop_creations_when_interrupted`]).
    #[cfg(unix)]
    pub fn spawn_terminate_listener(&self) {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use tokio::signal::unix::{signal, SignalKind};
        let tx = self.input_tx.clone();
        let mut terminate = match signal(SignalKind::terminate()) {
            Ok(stream) => stream,
            Err(e) => {
                tracing::warn!("cannot listen for SIGTERM: {e}");
                return;
            }
        };
        tokio::spawn(async move {
            while terminate.recv().await.is_some() {
                let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
                let _ = tx.send(InputMsg::Event {
                    read_at: std::time::Instant::now(),
                    action: Box::new(Action::RawKey(ctrl_c)),
                });
            }
        });
    }

    /// Tick every `interval_ms`. A tick the loop has not taken yet is not followed by
    /// a second one, so a stall or an open editor leaves one behind, not hundreds.
    pub fn spawn_tick(&self, interval_ms: u64) {
        let tx = self.tick_tx.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(interval_ms));
            interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if let Err(mpsc::error::TrySendError::Closed(())) = tx.try_send(()) {
                    break;
                }
            }
        });
    }

    /// The receiving ends, for the main loop.
    pub fn into_sources(self) -> Sources {
        Sources {
            input: self.input_rx,
            actions: self.rx,
            ticks: self.tick_rx,
            gate: StaleGate::default(),
        }
    }
}
