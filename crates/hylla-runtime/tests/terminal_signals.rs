//! The terminal watch, in a process of its own: a hangup this test sends reaches only this
//! process, so no other test's signal streams take it in.
#![cfg(unix)]

use std::time::Duration;

use hylla_runtime::{StopSignal, TerminalSignals};

mod real_wait {
    use super::*;

    /// A hangup that reaches the process is heard by the terminal watch and does not end the
    /// process.
    ///
    /// Red: in `TerminalSignals::next`, change `self.0.next_signal(LaunchStep::Signals).await` to
    /// `std::future::pending().await`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hangup_is_heard_by_the_terminal_watch() {
        let mut watch = TerminalSignals::watch().expect("the streams");
        // SAFETY: raise sends the signal to this process only, and the watch has taken it in.
        let sent = unsafe { libc::raise(libc::SIGHUP) };
        assert_eq!(sent, 0, "the hangup was sent");
        let heard = tokio::time::timeout(Duration::from_secs(5), watch.next()).await;
        assert_eq!(
            heard.ok(),
            Some(StopSignal::Hangup),
            "the hangup was not heard"
        );
        assert_eq!(StopSignal::Hangup.exit_status(), 129);
    }
}
