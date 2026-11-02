//! macOS App Nap lowers the priority and coalesces the timers of an app whose
//! windows nobody is looking at. A paired phone is served exactly then: the
//! owner is looking at the phone, not the Mac. So while any phone is on the
//! link the app holds a user-initiated activity, Apple's documented way to opt
//! out (`NSProcessInfo beginActivityWithOptions:reason:`), and lets it go with
//! the last phone. It still lets the Mac sleep when idle: a phone on the link
//! is no reason to keep the machine up.

use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

static AWAKE: LazyLock<Mutex<Option<Activity>>> = LazyLock::new(Mutex::default);

fn awake() -> MutexGuard<'static, Option<Activity>> {
    AWAKE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the app out of App Nap until [`let_nap`]. Holding it already is a
/// no-op: one hold covers every phone.
pub(super) fn keep_awake() {
    awake().get_or_insert_with(Activity::begin);
}

/// Ends the hold [`keep_awake`] took, if any.
pub(super) fn let_nap() {
    // Ended outside the lock: `endActivity:` is a call into Foundation.
    let ended = awake().take();
    drop(ended);
}

/// Whether the app holds its activity now.
#[cfg(test)]
pub(super) fn held() -> bool {
    awake().is_some()
}

/// No hold, as a launch finds it.
#[cfg(test)]
pub(super) fn reset() {
    let_nap();
}

/// Names the hold when a launch would not find it.
#[cfg(test)]
pub(super) fn touched(found: &mut Vec<&'static str>) {
    if held() {
        found.push("awake::AWAKE");
    }
}

#[cfg(target_os = "macos")]
struct Activity {
    token:
        objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_foundation::NSObjectProtocol>>,
}

// SAFETY: the token is an opaque object only ever handed back to
// `NSProcessInfo`, which Foundation documents as thread-safe (objc2 marks it
// Send and Sync). Nothing reads or mutates the token itself.
#[cfg(target_os = "macos")]
unsafe impl Send for Activity {}

#[cfg(target_os = "macos")]
impl Activity {
    fn begin() -> Self {
        use objc2_foundation::{ns_string, NSActivityOptions, NSProcessInfo};
        let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
            NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
            ns_string!("Serving a paired phone"),
        );
        log::info!("remote: holding off App Nap while a phone is on the link");
        Self { token }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Activity {
    fn drop(&mut self) {
        // SAFETY: the token is the one `beginActivityWithOptions:reason:`
        // returned, ended once, here.
        unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.token) };
        log::info!("remote: no phone on the link; App Nap may resume");
    }
}

/// Nothing throttles an unseen app here, so there is nothing to hold.
#[cfg(not(target_os = "macos"))]
struct Activity;

#[cfg(not(target_os = "macos"))]
impl Activity {
    fn begin() -> Self {
        Self
    }
}
