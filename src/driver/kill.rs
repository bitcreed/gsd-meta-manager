//! The group signal and teardown grace that stop a run. The agent leads its own process group, so
//! signaling only the driver's leaves it running (`pgrep -x claude` shows it).

use std::time::Duration;

use rustix::process::{Pid, Signal};

/// SIGTERM-to-SIGKILL wait in `launcher::run::stop_group`. A unit test holds it, plus the SIGKILL
/// reap window, under 15 seconds.
pub const DRIVER_TEARDOWN_GRACE: Duration = Duration::from_secs(12);

/// Through `rustix`, so no sign slip between `kill(pid)` and `kill(-pid)`. A zero or non-`pid_t`
/// pgid is refused: `kill(0, sig)` would hit the user's terminal session. All group signals go
/// through here.
pub(crate) fn signal_group(pgid: u32, sig: Signal) -> std::io::Result<()> {
    let raw = i32::try_from(pgid).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the recorded process group id does not fit a pid",
        )
    })?;

    let Some(group) = Pid::from_raw(raw) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "refusing to signal process group 0, which is the caller's own group",
        ));
    };

    rustix::process::kill_process_group(group, sig).map_err(std::io::Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SIGKILL cannot be caught, so this is a reap window, not a grace.
    const KILL_REAP_WINDOW: Duration = Duration::from_secs(2);

    /// A stop is verified this long afterwards.
    const CRITERION_VERIFICATION_POINT: Duration = Duration::from_secs(15);

    #[test]
    fn the_driver_grace_is_strictly_below_the_fifteen_second_verification_point() {
        assert!(
            DRIVER_TEARDOWN_GRACE < CRITERION_VERIFICATION_POINT,
            "the grace ({DRIVER_TEARDOWN_GRACE:?}) must be STRICTLY below the point at \
             which criterion #1 verifies ({CRITERION_VERIFICATION_POINT:?}), or even the \
             escalation path has not finished when the check runs and the criterion is \
             unverifiable by construction"
        );
        assert!(
            DRIVER_TEARDOWN_GRACE + KILL_REAP_WINDOW <= CRITERION_VERIFICATION_POINT,
            "the grace plus the SIGKILL reap window ({:?}) must still fit inside the \
             verification point ({CRITERION_VERIFICATION_POINT:?}): the escalation is \
             part of the stop, not something that happens after it",
            DRIVER_TEARDOWN_GRACE + KILL_REAP_WINDOW
        );
    }

    #[test]
    fn a_zero_process_group_is_refused_rather_than_signalled() {
        // Process group 0 is the caller's own: under a TUI the user's whole terminal session.
        let err = signal_group(0, Signal::TERM)
            .expect_err("process group 0 must never be signalled (T-17-37)");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);

        // And a value that cannot be a pid at all, which is the other way the
        // conversion could quietly produce a wrong group.
        let err = signal_group(u32::MAX, Signal::TERM)
            .expect_err("a pgid that does not fit a pid must be refused");
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    }

    /// A signal to a leader's pgid reaches the other members too; the launcher's teardown relies on
    /// it.
    #[test]
    fn a_signal_to_a_process_group_reaches_a_member_of_it() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};

        // `sh` leads a fresh group of its own and forks `sleep` into it; the
        // trailing `; :` stops dash replacing the shell image with the sleep.
        let mut leader = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("sleep 30 & wait; :")
            .process_group(0)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("`sh` is on PATH");
        let pgid = leader.id();

        signal_group(pgid, Signal::TERM).expect("a live group accepts the signal");

        let status = leader.wait().expect("the group leader is reaped");
        assert_eq!(
            status.signal(),
            Some(Signal::TERM.as_raw()),
            "the leader must have died of the SIGTERM sent to its group, got {status:?}"
        );
    }
}
