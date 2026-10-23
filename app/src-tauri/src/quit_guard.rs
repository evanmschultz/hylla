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
//! Shutting down, restarting or logging out of the Mac asks too, as any
//! terminal app does (DL-645 item 3): AppKit sends those through the same
//! `terminate:`, and a cancelled one stops the shutdown until the person
//! answers. The system's reason never skips the question; it is handed to the
//! page, because there macOS ends everything, the terminal service included,
//! and the question must say the terminals end (DL-653 item 2).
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

/// Why the quit was asked for, as the system's quit event says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Cmd-Q, the menu, the Dock, or anything that names no reason.
    Person,
    Shutdown,
    Restart,
    Logout,
}

impl Reason {
    pub const ALL: [Self; 4] = [Self::Person, Self::Shutdown, Self::Restart, Self::Logout];

    /// The reason a quit Apple Event's `keyReason` attribute carries.
    pub fn of_code(code: u32) -> Self {
        match &code.to_be_bytes() {
            b"shut" | b"rsdn" => Self::Shutdown,
            b"rest" | b"rrst" => Self::Restart,
            b"logo" | b"rlgo" => Self::Logout,
            _ => Self::Person,
        }
    }

    /// The [`ASK_EVENT`] payload; `QuitReason` in
    /// `src/app/hooks/useAppCloseGuard.ts` reads these words.
    pub fn word(self) -> &'static str {
        match self {
            Self::Person => "quit",
            Self::Shutdown => "shutdown",
            Self::Restart => "restart",
            Self::Logout => "logout",
        }
    }
}

/// A quit already answered, an update's quit, and a quit with no page to ask
/// go through; every other one asks, whatever the reason: shutting the Mac
/// down asks as Cmd-Q does.
pub fn decide(quitting: bool, updating: bool, listening: bool, _reason: Reason) -> Answer {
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

/// What the window-state store held as a quit was asked: where it goes, and
/// its bytes.
type Kept = (std::path::PathBuf, Vec<u8>);
static KEPT_FRAMES: std::sync::Mutex<Option<Kept>> = std::sync::Mutex::new(None);

fn kept_frames() -> std::sync::MutexGuard<'static, Option<Kept>> {
    KEPT_FRAMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Before a quit brings the main window back to ask: the frames the person
/// left the windows at, saved now. A window back from the Dock may be given
/// another frame by something outside the app, a tiling window manager among
/// them, and the store would keep that one; an answered quit puts these back
/// instead. Kept for every quit, whether or not the window reads as in the
/// Dock yet: AppKit may already be bringing it back by the time a quit is
/// handled, and a frame changed while the question shows is never the
/// person's.
pub fn keep_frames_before_asking<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    flags: tauri_plugin_window_state::StateFlags,
) {
    use tauri::Manager as _;
    use tauri_plugin_window_state::AppHandleExt as _;
    *kept_frames() = None;
    // A minimised window is skipped by the store, which keeps the frame it had
    // before the Dock; any other window is saved as it is now.
    let kept = app
        .save_window_state(flags)
        .map_err(|e| e.to_string())
        .and_then(|()| app.path().app_config_dir().map_err(|e| e.to_string()))
        .map(|dir| dir.join(app.filename()))
        .and_then(|path| {
            std::fs::read(&path)
                .map(|bytes| (path.clone(), bytes))
                .map_err(|e| format!("{}: {e}", path.display()))
        });
    match kept {
        Ok(kept) => {
            log::info!(
                "quit: the window frames from before the question are kept from {}",
                kept.0.display()
            );
            *kept_frames() = Some(kept);
        }
        Err(e) => log::error!(
            "quit: the window's frame before the question was not kept, so it may open \
             again at the frame it was given to ask: {e}"
        ),
    }
}

/// The person kept the app open: the window as it is now is theirs.
pub fn forget_kept_frames() {
    *kept_frames() = None;
}

/// At exit, after the window-state store wrote what it saw: an answered quit
/// leaves the frames from before its question.
pub fn put_kept_frames_back() {
    put_back(QUITTING.load(Ordering::SeqCst));
}

/// [`put_kept_frames_back`] for an exit that is, or is not, an answered quit.
fn put_back(quitting: bool) {
    if !quitting {
        return;
    }
    let Some((path, bytes)) = kept_frames().take() else {
        return;
    };
    match std::fs::write(&path, bytes) {
        Ok(()) => log::info!(
            "quit: the window frames from before the question are back in {}",
            path.display()
        ),
        Err(e) => log::error!(
            "quit: the window's frame from before the question was not put back in {}: {e}",
            path.display()
        ),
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

/// What a quit request for `reason` comes to now.
pub fn answer_now(reason: Reason) -> Answer {
    decide(
        QUITTING.load(Ordering::SeqCst),
        updating(),
        LISTENING.load(Ordering::SeqCst),
        reason,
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

    use super::{answer_now, Answer, Reason, ASK_EVENT, MAIN};

    /// `keyReason`, the quit Apple Event's attribute naming why.
    const KEY_REASON: u32 = u32::from_be_bytes(*b"why?");

    /// Why AppKit is quitting the app now, from the Apple Event it is
    /// handling; a quit with no such event is the person's.
    fn reason_now() -> Reason {
        // SAFETY: on the main thread, inside AppKit's own terminate:
        // handling; each message is sent to a live object or nil-checked
        // first, and the selectors are NSAppleEventManager's and
        // NSAppleEventDescriptor's own.
        unsafe {
            let Some(class) = AnyClass::get(c"NSAppleEventManager") else {
                return Reason::Person;
            };
            let manager: *mut AnyObject = msg_send![class, sharedAppleEventManager];
            if manager.is_null() {
                return Reason::Person;
            }
            let event: *mut AnyObject = msg_send![manager, currentAppleEvent];
            if event.is_null() {
                return Reason::Person;
            }
            let why: *mut AnyObject = msg_send![event, attributeDescriptorForKeyword: KEY_REASON];
            if why.is_null() {
                return Reason::Person;
            }
            let code: u32 = msg_send![why, typeCodeValue];
            Reason::of_code(code)
        }
    }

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
        let reason = reason_now();
        // Logged: the real-app suite reads it as proof the reason arrived.
        if reason != Reason::Person {
            log::info!("quit: the system asks Hylla to quit for a {reason:?}");
        }
        if answer_now(reason) == Answer::Quit {
            return TERMINATE_NOW;
        }
        let Some(app) = APP.get() else {
            return TERMINATE_NOW;
        };
        // Here, inside AppKit's own handling of the quit, before the window
        // is brought back and given any other frame.
        super::keep_frames_before_asking(app, crate::WINDOW_STATE_FLAGS);
        match app.emit_to(MAIN, ASK_EVENT, reason.word()) {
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
    /// through without asking; shutting down, restarting and logging out ask
    /// exactly as the person's own quit does (DL-645 item 3).
    #[test]
    fn every_quit_asks_but_an_answered_one_an_update_or_one_with_nobody_to_ask() {
        for reason in Reason::ALL {
            let mut asked = Vec::new();
            for quitting in [false, true] {
                for updating in [false, true] {
                    for listening in [false, true] {
                        if decide(quitting, updating, listening, reason) == Answer::Ask {
                            asked.push((quitting, updating, listening));
                        }
                    }
                }
            }
            assert_eq!(asked, [(false, false, true)], "{reason:?}");
        }
    }

    /// The system's quit reasons read as what they are, and anything else as
    /// the person's own quit.
    #[test]
    fn the_systems_quit_reasons_read_back() {
        let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
        for (four, reason) in [
            (b"shut", Reason::Shutdown),
            (b"rsdn", Reason::Shutdown),
            (b"rest", Reason::Restart),
            (b"rrst", Reason::Restart),
            (b"logo", Reason::Logout),
            (b"rlgo", Reason::Logout),
            (b"quit", Reason::Person),
            (b"\0\0\0\0", Reason::Person),
        ] {
            assert_eq!(Reason::of_code(code(four)), reason, "{four:?}");
        }
    }

    /// Cancel keeps the app open, so the window as it is now is the person's:
    /// the frames kept as the question came up must not be written back over
    /// it at a later quit. The control: the same frames, not forgotten, are
    /// written back, so the file read below can see a write.
    #[test]
    fn cancel_forgets_the_frames_kept_before_the_question() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let path = dir.path().join("window-state.json");
        let keep = || {
            *kept_frames() = Some((path.clone(), b"before the question".to_vec()));
            std::fs::write(&path, b"moved after cancel").expect("the store's file");
        };

        keep();
        put_back(true);
        let not_forgotten = std::fs::read(&path).expect("read back");

        keep();
        crate::app_quit_cancelled();
        put_back(true);
        let cancelled = std::fs::read(&path).expect("read back");

        assert_eq!(
            [not_forgotten.as_slice(), cancelled.as_slice()],
            [&b"before the question"[..], &b"moved after cancel"[..]]
        );
    }

    /// The page tells a shutdown from a quit only by these words, so each
    /// must be one the page reads, and no two alike.
    #[test]
    fn each_reason_is_a_word_the_page_reads() {
        let src = include_str!("../../src/app/hooks/useAppCloseGuard.ts");
        let declared = src
            .lines()
            .find_map(|l| l.strip_prefix("export const QUIT_REASONS = "))
            .expect("QUIT_REASONS declared in useAppCloseGuard.ts");
        let words: Vec<&str> = Reason::ALL.iter().map(|r| r.word()).collect();
        let want = format!(
            "[{}] as const;",
            words
                .iter()
                .map(|w| format!("{w:?}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert_eq!(declared.trim(), want);
    }
}
