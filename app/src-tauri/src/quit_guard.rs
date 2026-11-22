//! No quit asks the person anything. A person's quit is held only while the
//! main page saves what it holds, then goes through. The Mac's own shutdown,
//! restart or logout is never held.
//!
//! Closing the main window reaches the page as a close request, which the
//! page holds for its saves itself. Cmd-Q, the menu's Quit and the Dock's
//! Quit do not: AppKit sends them all to `-[NSApplication terminate:]`, and
//! tao's app delegate has no `applicationShouldTerminate:`, so AppKit would
//! end the process before the page saved. This adds that one method to the
//! delegate's class: a person's quit is cancelled, and the main page is told
//! to save. The page then ends the app through [`quit_now`], which never
//! passes through `terminate:`. The page bounds its own saves and quits
//! whether or not they succeeded; nothing here shows a window. A page that
//! never asks to quit, because it crashed, is stuck or lost its call, does
//! not keep the app open: [`HOLD_MAX`] after the hold the app quits by itself.
//!
//! Shutting down, restarting or logging out of the Mac reaches the same
//! `terminate:`, and goes through at once. AppKit reports a cancelled
//! terminate to the system as this app refusing, which calls the Mac's
//! shutdown, restart or logout off; so that quit is never cancelled, and
//! nothing waits for the page there: whatever the page had not saved by then
//! is not saved. The quit's Apple Event names the system as its cause
//! ([`from_system`]); a quit that names none is the person's.
//!
//! A quit while an update quits the app (`update_now`), or while no page
//! listens, goes through at once too: the update's page has saved already,
//! and with no page there is nothing to save.
//!
//! A quit that goes through at once ends in AppKit, never in [`quit_now`].
//! The app's own cleanup (`RunEvent::Exit` in `lib.rs`) then runs only
//! because tao's delegate answers `applicationWillTerminate:` with its exit
//! path; nothing here runs it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// How long a held quit waits for the page to ask to quit. A little past the
/// page's own bound on its saves (`SAVE_WITHIN_MS` in
/// `app/src/app/hooks/useAppCloseGuard.ts`), so a page that works always
/// answers first.
pub const HOLD_MAX: Duration = Duration::from_secs(8);

/// Told to the main page when a quit waits for its saves. It carries no
/// payload.
pub const ASK_EVENT: &str = "hylla:quit-asked";
/// The one window whose page saves before a quit.
pub const MAIN: &str = "main";

/// Set while the main page listens for [`ASK_EVENT`]; a reload or the
/// window's end clears it until the new page says it listens again.
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Set once the page has saved and asked to quit, or the system's quit was
/// let through: the app is on its way out.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// What a quit request comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It goes through now.
    Quit,
    /// It waits while the page saves, which then quits.
    Hold,
}

/// Whether a quit Apple Event's `keyReason` attribute says the Mac is
/// shutting down, restarting or logging out. Any other code is a person's
/// quit.
pub fn from_system(code: u32) -> bool {
    matches!(
        &code.to_be_bytes(),
        b"shut" | b"rsdn" | b"rest" | b"rrst" | b"logo" | b"rlgo"
    )
}

/// The system's quit, a quit the page already saved for, an update's quit,
/// and a quit with no page to save go through; only a person's quit with a
/// page still to save is held. The system's is never held: cancelling it
/// calls the Mac's shutdown, restart or logout off.
pub fn decide(quitting: bool, updating: bool, listening: bool, system: bool) -> Answer {
    if system || quitting || updating || !listening {
        Answer::Quit
    } else {
        Answer::Hold
    }
}

/// Whether the app quits by itself once a held quit has waited [`HOLD_MAX`]:
/// only when neither the page nor an update is already ending the app.
pub fn hold_ran_out(quitting: bool, updating: bool) -> bool {
    !quitting && !updating
}

/// The page in window `label` listens for [`ASK_EVENT`].
pub fn listening(label: &str) {
    if label == MAIN {
        LISTENING.store(true, Ordering::SeqCst);
    }
}

/// Whether the main page listens now, and so holds whatever files it has
/// open: an update must hear from it before quitting.
pub fn page_listening() -> bool {
    LISTENING.load(Ordering::SeqCst)
}

/// The page in window `label` is gone: reloading, or its window closed.
pub fn page_gone(label: &str) {
    if label == MAIN {
        LISTENING.store(false, Ordering::SeqCst);
    }
}

/// The page has saved what it could: no later quit is held, and the app
/// exits through its own path, which runs the cleanup `RunEvent::Exit` runs.
pub fn quit_now<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    QUITTING.store(true, Ordering::SeqCst);
    app.exit(0);
}

fn updating() -> bool {
    #[cfg(unix)]
    {
        crate::update_now::updating()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// What a quit request comes to now; `system` when the Mac's shutdown,
/// restart or logout asks for it.
pub fn answer_now(system: bool) -> Answer {
    decide(
        QUITTING.load(Ordering::SeqCst),
        updating(),
        LISTENING.load(Ordering::SeqCst),
        system,
    )
}

#[cfg(target_os = "macos")]
pub use macos::install;

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::OnceLock;

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use tauri::{AppHandle, Emitter};

    use super::{answer_now, Answer, ASK_EVENT, MAIN};

    /// `keyReason`, the quit Apple Event's attribute naming why.
    const KEY_REASON: u32 = u32::from_be_bytes(*b"why?");

    /// Whether the Mac's shutdown, restart or logout is why AppKit is
    /// quitting the app now, from the Apple Event it is handling; a quit
    /// with no such event is the person's.
    fn system_quit_now() -> bool {
        // SAFETY: on the main thread, inside AppKit's own terminate:
        // handling; each message is sent to a live object or nil-checked
        // first, and the selectors are NSAppleEventManager's and
        // NSAppleEventDescriptor's own.
        unsafe {
            let Some(class) = AnyClass::get(c"NSAppleEventManager") else {
                return false;
            };
            let manager: *mut AnyObject = msg_send![class, sharedAppleEventManager];
            if manager.is_null() {
                return false;
            }
            let event: *mut AnyObject = msg_send![manager, currentAppleEvent];
            if event.is_null() {
                return false;
            }
            let why: *mut AnyObject = msg_send![event, attributeDescriptorForKeyword: KEY_REASON];
            if why.is_null() {
                return false;
            }
            let code: u32 = msg_send![why, typeCodeValue];
            super::from_system(code)
        }
    }

    /// Set while a held quit's bound runs, so a quit asked again starts no
    /// second one.
    #[cfg(not(feature = "wdio"))]
    static BOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Quits the app [`super::HOLD_MAX`] from now unless the page or an
    /// update has ended it by then. Not in the driven test build, whose
    /// tests hold the page's own quit at its IPC to read the page.
    #[cfg(not(feature = "wdio"))]
    fn bound_the_hold(app: &AppHandle) {
        use std::sync::atomic::Ordering;

        if BOUND.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = app.clone();
        let started = std::thread::Builder::new()
            .name("hylla-quit-hold".into())
            .spawn(move || {
                std::thread::sleep(super::HOLD_MAX);
                BOUND.store(false, Ordering::SeqCst);
                if super::hold_ran_out(super::QUITTING.load(Ordering::SeqCst), super::updating()) {
                    log::error!(
                        "quit: the main page did not ask to quit within {} s of being told \
                         to save, so the app quits with what was saved by then",
                        super::HOLD_MAX.as_secs()
                    );
                    super::quit_now(&app);
                }
            });
        if let Err(e) = started {
            BOUND.store(false, Ordering::SeqCst);
            log::error!("quit: the held quit has no bound; its thread did not start: {e}");
        }
    }

    #[cfg(feature = "wdio")]
    fn bound_the_hold(_app: &AppHandle) {}

    /// AppKit's `NSApplicationTerminateReply`.
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    type ShouldTerminate =
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;

    /// Makes a person's `terminate:` wait for the main page's saves, and
    /// lets the system's through. Called once,
    /// from setup, on the main thread, after tao has set its app delegate.
    ///
    /// # Errors
    /// There is no app delegate, or its class already answers
    /// `applicationShouldTerminate:`, so this one would not run.
    pub fn install(app: &AppHandle) -> Result<(), String> {
        APP.set(app.clone())
            .map_err(|_| "the quit hold was installed twice".to_owned())?;
        // SAFETY: on the main thread (setup), with AppKit loaded; the IMP
        // added has the signature `applicationShouldTerminate:` declares.
        unsafe {
            let ns_app: *mut AnyObject = msg_send![
                AnyClass::get(c"NSApplication").ok_or("AppKit has no NSApplication")?,
                sharedApplication
            ];
            let delegate: *mut AnyObject = msg_send![ns_app, delegate];
            if delegate.is_null() {
                return Err("the app has no AppKit delegate".to_owned());
            }
            let class = (*delegate).class();
            let added = objc2::ffi::class_addMethod(
                class as *const AnyClass as *mut AnyClass,
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<ShouldTerminate, Imp>(should_terminate),
                c"Q@:@".as_ptr(),
            );
            if !added.as_bool() {
                return Err(format!(
                    "{} already answers applicationShouldTerminate:, so Cmd-Q, the menu's Quit \
                     and the Dock's Quit would not wait for the page's saves, and nothing \
                     here would let the Mac's shutdown through; the quit hold needs updating",
                    class.name().to_string_lossy()
                ));
            }
        }
        Ok(())
    }

    unsafe extern "C-unwind" fn should_terminate(
        _this: *mut AnyObject,
        _sel: Sel,
        _sender: *mut AnyObject,
    ) -> usize {
        let system = system_quit_now();
        if answer_now(system) == Answer::Quit {
            if system {
                // No page is told and no bound is started. The bound of an
                // earlier held quit, still running, must find the app
                // already on its way out.
                super::QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
                log::info!(
                    "quit: the Mac is shutting down, restarting or logging out, so the \
                     quit goes through without waiting for the page's saves"
                );
            }
            return TERMINATE_NOW;
        }
        let Some(app) = APP.get() else {
            return TERMINATE_NOW;
        };
        match app.emit_to(MAIN, ASK_EVENT, ()) {
            Ok(()) => {
                bound_the_hold(app);
                TERMINATE_CANCEL
            }
            Err(e) => {
                // Nobody can save; holding the quit would leave the person
                // no way out but Force Quit.
                log::error!(
                    "quit: the main page could not be told to save, so the quit goes on \
                     with nothing saved: {e}"
                );
                TERMINATE_NOW
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A person's quit is held for the page's saves only when a page
    /// listens, no update is quitting the app, and the page has not already
    /// saved.
    #[test]
    fn a_persons_quit_is_held_only_while_a_listening_page_has_yet_to_save() {
        let mut held = Vec::new();
        for quitting in [false, true] {
            for updating in [false, true] {
                for listening in [false, true] {
                    if decide(quitting, updating, listening, false) == Answer::Hold {
                        held.push((quitting, updating, listening));
                    }
                }
            }
        }
        assert_eq!(held, [(false, false, true)]);
    }

    /// The Mac's shutdown, restart or logout is never held, whatever the
    /// page is doing: a held one is called off. The control is the person's
    /// quit above, which is held with a listening page.
    #[test]
    fn the_systems_quit_is_never_held() {
        for quitting in [false, true] {
            for updating in [false, true] {
                for listening in [false, true] {
                    assert_eq!(
                        decide(quitting, updating, listening, true),
                        Answer::Quit,
                        "quitting {quitting}, updating {updating}, listening {listening}"
                    );
                }
            }
        }
        assert_eq!(decide(false, false, true, false), Answer::Hold);
    }

    /// The system's quit reasons read as the system's, and anything else as
    /// the person's own quit.
    #[test]
    fn only_the_systems_quit_reasons_read_as_the_systems() {
        let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
        for (four, system) in [
            (b"shut", true),
            (b"rsdn", true),
            (b"rest", true),
            (b"rrst", true),
            (b"logo", true),
            (b"rlgo", true),
            (b"quit", false),
            (b"why?", false),
            (b"\0\0\0\0", false),
        ] {
            assert_eq!(from_system(code(four)), system, "{four:?}");
        }
    }

    /// A held quit whose page never asks to quit ends the app at its bound;
    /// one the page or an update is already ending is left to them.
    #[test]
    fn a_held_quit_the_page_never_ends_quits_by_itself_at_its_bound() {
        assert!(hold_ran_out(false, false));
        assert!(!hold_ran_out(true, false));
        assert!(!hold_ran_out(false, true));
        assert!(!hold_ran_out(true, true));
        assert!(
            HOLD_MAX > Duration::from_secs(5),
            "the bound must outlast the page's own 5 s bound on its saves"
        );
    }
}
