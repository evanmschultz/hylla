//! One-shot faults for the real-app tests, built only with the `wdio` feature,
//! so no shipped binary holds them. A test arms one by emitting its event from
//! the page; the next call it names fails once, and the fault disarms.
//!
//! A reattach that fails while its shell still runs happens inside a reloaded
//! page's first load, before WebDriver can reach that page, so the test arms it
//! here, in the app, and then reloads.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Listener};

/// Arms "fail the next `pty_reattach`".
pub const FAIL_NEXT_REATTACH_EVENT: &str = "wdio-fail-next-reattach";
/// Arms "fail the next `pty_shells_read`".
pub const FAIL_NEXT_SHELLS_READ_EVENT: &str = "wdio-fail-next-shells-read";

static FAIL_NEXT_REATTACH: AtomicBool = AtomicBool::new(false);
static FAIL_NEXT_SHELLS_READ: AtomicBool = AtomicBool::new(false);

/// Listens for the page's arming for the life of the app.
pub fn install(app: &AppHandle) {
    for (event, fault) in [
        (FAIL_NEXT_REATTACH_EVENT, &FAIL_NEXT_REATTACH),
        (FAIL_NEXT_SHELLS_READ_EVENT, &FAIL_NEXT_SHELLS_READ),
    ] {
        app.listen_any(event, move |_| {
            log::warn!("wdio fault: {event} armed; the next call fails once");
            fault.store(true, Ordering::SeqCst);
        });
    }
}

/// Whether this `pty_reattach` is the one to fail; true once per arming.
pub fn reattach_fails() -> bool {
    FAIL_NEXT_REATTACH.swap(false, Ordering::SeqCst)
}

/// Whether this `pty_shells_read` is the one to fail; true once per arming.
pub fn shells_read_fails() -> bool {
    FAIL_NEXT_SHELLS_READ.swap(false, Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_armed_call_fails_exactly_once_and_only_that_call() {
        assert_eq!([reattach_fails(), shells_read_fails()], [false, false]);
        FAIL_NEXT_REATTACH.store(true, Ordering::SeqCst);
        assert_eq!(
            [shells_read_fails(), reattach_fails(), reattach_fails()],
            [false, true, false]
        );
        FAIL_NEXT_SHELLS_READ.store(true, Ordering::SeqCst);
        assert_eq!(
            [reattach_fails(), shells_read_fails(), shells_read_fails()],
            [false, true, false]
        );
    }
}
