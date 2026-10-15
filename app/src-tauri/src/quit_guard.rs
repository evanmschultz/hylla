//! Every quit a person starts asks first, whichever way they start it.
//!
//! Closing the main window reaches the page as a close request, which the
//! page answers itself. Cmd-Q, the menu's Quit and the Dock's Quit do not:
//! AppKit sends them all to `-[NSApplication terminate:]`, and tao's app
//! delegate has no `applicationShouldTerminate:`, so AppKit would end the
//! process with no question. This adds that one method to the delegate's
//! class: a quit is cancelled, and the main page is told to ask. The page's
//! Quit then ends the app through [`quit_now`], which never passes through
//! `terminate:`. The main window is brought back as it asks, since the
//! question shows only there and that window may be minimised or behind
//! Settings.
//!
//! An update's "update now" (`update_now`) is the one quit that does not ask.
//! A quit while no page listens goes through, as there is nobody to ask.

use std::sync::atomic::{AtomicBool, Ordering};

/// Told to the main page when a quit waits for its question.
pub const ASK_EVENT: &str = "hylla:quit-asked";
/// The one window whose page asks.
pub const MAIN: &str = "main";

/// Set while the main page listens for [`ASK_EVENT`]; a reload or the
/// window's end clears it until the new page says it listens again.
static LISTENING: AtomicBool = AtomicBool::new(false);
/// Set once a quit was answered: the app is on its way out.
static QUITTING: AtomicBool = AtomicBool::new(false);

/// What a quit request comes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// It goes through now.
    Quit,
    /// It waits for the person's answer.
    Ask,
}

/// A quit already answered, an update's quit, and a quit with no page to ask
/// go through; every other one asks.
pub fn decide(quitting: bool, updating: bool, listening: bool) -> Answer {
    if quitting || updating || !listening {
        Answer::Quit
    } else {
        Answer::Ask
    }
}

/// The page in window `label` listens for [`ASK_EVENT`].
pub fn listening(label: &str) {
    if label == MAIN {
        LISTENING.store(true, Ordering::SeqCst);
    }
}

/// The page in window `label` is gone: reloading, or its window closed.
pub fn page_gone(label: &str) {
    if label == MAIN {
        LISTENING.store(false, Ordering::SeqCst);
    }
}

/// The person answered Quit: nothing asks again, and the app exits through
/// its own path, which runs the cleanup `RunEvent::Exit` runs.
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

/// What a quit request comes to now.
pub fn answer_now() -> Answer {
    decide(
        QUITTING.load(Ordering::SeqCst),
        updating(),
        LISTENING.load(Ordering::SeqCst),
    )
}

#[cfg(target_os = "macos")]
pub use macos::install;

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::OnceLock;

    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{msg_send, sel};
    use tauri::{AppHandle, Emitter, Manager};

    use super::{answer_now, Answer, ASK_EVENT, MAIN};

    /// AppKit's `NSApplicationTerminateReply`.
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    type ShouldTerminate =
        unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;

    /// Makes every `terminate:` ask the main page first. Called once, from
    /// setup, on the main thread, after tao has set its app delegate.
    ///
    /// # Errors
    /// There is no app delegate, or its class already answers
    /// `applicationShouldTerminate:`, so this one would not run.
    pub fn install(app: &AppHandle) -> Result<(), String> {
        APP.set(app.clone())
            .map_err(|_| "the quit question was installed twice".to_owned())?;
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
                     and the Dock's Quit would not ask; the quit question needs updating",
                    class.name().to_string_lossy()
                ));
            }
        }
        Ok(())
    }

    /// Brings the main window, where the quit question shows, back in front
    /// (`focus::bring_back`).
    fn bring_main_back(app: &AppHandle) {
        let Some(main) = app.get_webview_window(MAIN) else {
            log::error!("quit: there is no main window to show the question in");
            return;
        };
        if let Err(e) = crate::focus::bring_back(&main) {
            log::error!("quit: the main window could not be brought back: {e}");
        }
    }

    unsafe extern "C-unwind" fn should_terminate(
        _this: *mut AnyObject,
        _sel: Sel,
        _sender: *mut AnyObject,
    ) -> usize {
        if answer_now() == Answer::Quit {
            return TERMINATE_NOW;
        }
        let Some(app) = APP.get() else {
            return TERMINATE_NOW;
        };
        match app.emit_to(MAIN, ASK_EVENT, ()) {
            Ok(()) => {
                // After AppKit's own handling of this quit returns: the
                // question shows only in the main window, which may be
                // minimised or behind Settings.
                let handle = app.clone();
                if let Err(e) = app.run_on_main_thread(move || bring_main_back(&handle)) {
                    log::error!("quit: the main window could not be brought back: {e}");
                }
                TERMINATE_CANCEL
            }
            Err(e) => {
                // Nobody can be asked; holding the quit would leave the
                // person no way out but Force Quit.
                log::error!("quit: the main page could not be asked, so the quit goes on: {e}");
                TERMINATE_NOW
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only an answered quit, an update, or a quit with no page to ask goes
    /// through without asking.
    #[test]
    fn every_quit_asks_but_an_answered_one_an_update_or_one_with_nobody_to_ask() {
        let mut asked = Vec::new();
        for quitting in [false, true] {
            for updating in [false, true] {
                for listening in [false, true] {
                    if decide(quitting, updating, listening) == Answer::Ask {
                        asked.push((quitting, updating, listening));
                    }
                }
            }
        }
        assert_eq!(asked, [(false, false, true)]);
    }
}
