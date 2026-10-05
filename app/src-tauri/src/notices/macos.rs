//! The macOS side of notices: posting one the person can click to land on its
//! target, and reading whether the person is at the desktop.
//!
//! Posting goes through `NSUserNotificationCenter` with our own delegate. The
//! notification plugin posts through the same center but drops the click, so a
//! notice from it could only bring the app forward, never open its terminal.
//! The center holds one delegate, and the plugin installs its own the first
//! time it posts, so on macOS the app posts every system notice here.
//! The center is deprecated in favour of `UserNotifications`; it is what the
//! pinned plugin itself uses, and moving both is its own change.
//!
//! Presence reads Quartz: seconds since the last input event, and whether the
//! session's screen is locked.

// WHY: the NSUserNotification API is deprecated, and this module uses it on purpose (see above).
#![allow(deprecated)]

use std::cell::OnceCell;
use std::collections::HashSet;
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Mutex, OnceLock, PoisonError};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{
    NSObject, NSObjectProtocol, NSString, NSUserNotification, NSUserNotificationCenter,
    NSUserNotificationCenterDelegate,
};
use tauri::{Emitter, Manager};

use super::{
    launch, notice_id, why_no_target, LostReason, NoticeTarget, Targets, NOTICE_LOST_EVENT,
    NOTICE_OPEN_EVENT,
};

/// The app a click reaches, set at launch.
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// How many unclicked notices keep their target. Notification Center shows far
/// fewer than this per app, so an eviction means the pruning below is not
/// seeing dismissals, and it is logged.
const MAX_TARGETS: usize = 200;

/// Each posted notice's target by its identifier; taken when it is clicked.
static TARGETS: Mutex<Targets> = Mutex::new(Targets::new(MAX_TARGETS));

fn targets() -> std::sync::MutexGuard<'static, Targets> {
    TARGETS.lock().unwrap_or_else(PoisonError::into_inner)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and this class does not
    // implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct NoticeDelegate;

    // SAFETY: NSObjectProtocol has no safety requirements.
    unsafe impl NSObjectProtocol for NoticeDelegate {}

    // SAFETY: both signatures match the protocol's.
    unsafe impl NSUserNotificationCenterDelegate for NoticeDelegate {
        // macOS's own word that the notice reached Notification Center; the
        // post itself returns nothing.
        #[unsafe(method(userNotificationCenter:didDeliverNotification:))]
        fn did_deliver(
            &self,
            _center: &NSUserNotificationCenter,
            notification: &NSUserNotification,
        ) {
            if let Some(id) = notification.identifier() {
                targets().mark_delivered(&id.to_string());
            }
            log::info!("notices: macOS delivered one");
        }

        #[unsafe(method(userNotificationCenter:didActivateNotification:))]
        fn did_activate(
            &self,
            center: &NSUserNotificationCenter,
            notification: &NSUserNotification,
        ) {
            let Some(id) = notification.identifier() else {
                return;
            };
            center.removeDeliveredNotification(notification);
            let id = id.to_string();
            let opened = match targets().take(&id) {
                Some(target) => Ok(target),
                None => Err(why_no_target(&id, launch())),
            };
            match &opened {
                Ok(_) => log::info!("notices: a notice was clicked; opening its target"),
                Err(why) => log::warn!("notices: a clicked notice has no target: {why:?}"),
            }
            if let Some(app) = APP.get() {
                open(app.clone(), opened);
            }
        }

        // The center hides a notice while the app is frontmost; the webview
        // already decided this one should show, so it does.
        #[unsafe(method(userNotificationCenter:shouldPresentNotification:))]
        fn should_present(
            &self,
            _center: &NSUserNotificationCenter,
            _notification: &NSUserNotification,
        ) -> bool {
            true
        }
    }
);

impl NoticeDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's `init` signature is correct.
        unsafe { msg_send![super(this), init] }
    }
}

thread_local! {
    /// The center holds its delegate weakly; this keeps ours alive.
    static DELEGATE: OnceCell<Retained<NoticeDelegate>> = const { OnceCell::new() };
}

/// The app's notification center, or `None` for a process macOS gives none:
/// a binary run outside an app bundle, as the launch tests and a plain
/// `cargo run` are. The generated binding aborts the process on that nil.
fn default_center() -> Option<Retained<NSUserNotificationCenter>> {
    // SAFETY: a class method that takes no arguments and returns an object or
    // nil; the `Option` return type takes the nil.
    unsafe {
        msg_send![
            objc2::class!(NSUserNotificationCenter),
            defaultUserNotificationCenter
        ]
    }
}

fn hear_clicks(mtm: MainThreadMarker, center: &NSUserNotificationCenter) {
    DELEGATE.with(|cell| {
        let delegate = cell.get_or_init(|| NoticeDelegate::new(mtm));
        // SAFETY: DELEGATE keeps the object alive for the thread's life.
        unsafe { center.setDelegate(Some(ProtocolObject::from_ref(&**delegate))) };
    });
}

/// Makes this run the one that hears clicks from launch, not from its first
/// post: Notification Center keeps an earlier run's notices, and a click on
/// one must say it is from before the restart even when this run has posted
/// nothing yet. Runs on the main thread, where app setup runs.
pub fn install(app: &tauri::AppHandle) {
    let _ = APP.set(app.clone()); // WHY: set once per run; a second call carries the same handle.
    let Some(mtm) = MainThreadMarker::new() else {
        log::error!("notices: setup ran off the main thread; clicks are heard only after a post");
        return;
    };
    let Some(center) = default_center() else {
        log::warn!("notices: macOS gives this process no notification center (it is not an app bundle); no notice can be shown or clicked");
        return;
    };
    hear_clicks(mtm, &center);
    log::info!("notices: listening for clicks on notices");
    super::clear_earlier_if_unseen(&app.config().identifier, || {
        center.removeAllDeliveredNotifications();
    });
}

/// Brings the main window forward, unless the build runs unseen, and tells
/// the webview what to open, or why nothing can be. Off the main thread:
/// this runs inside the delegate callback, and window calls from there wait
/// on the very loop that is running them.
fn open(app: tauri::AppHandle, opened: Result<Option<NoticeTarget>, LostReason>) {
    tauri::async_runtime::spawn(async move {
        super::answer_click(
            &app.config().identifier,
            || {
                let Some(main) = app.get_webview_window("main") else {
                    return Ok(());
                };
                main.unminimize()
                    .and_then(|()| main.show())
                    .and_then(|()| main.set_focus())
                    .map_err(|e| e.to_string())
            },
            || {
                match opened {
                    Ok(Some(target)) => app.emit_to("main", NOTICE_OPEN_EVENT, target),
                    Ok(None) => Ok(()),
                    Err(why) => app.emit_to("main", NOTICE_LOST_EVENT, why),
                }
                .map_err(|e| e.to_string())
            },
        );
    });
}

/// Posts one notice; a click opens `target`, or with none brings the app
/// forward.
///
/// # Errors
/// The main thread could not be reached.
pub fn post(
    app: &tauri::AppHandle,
    title: &str,
    body: &str,
    target: Option<NoticeTarget>,
) -> Result<(), String> {
    let _ = APP.set(app.clone()); // WHY: the handle is the same for every post and for install; the first one set wins.
    let id = notice_id(launch());
    let (title, body) = (title.to_owned(), body.to_owned());
    app.run_on_main_thread(move || {
        let Some(mtm) = MainThreadMarker::new() else {
            log::error!("notices: posting ran off the main thread; nothing was shown");
            return;
        };
        let Some(center) = default_center() else {
            log::error!("notices: macOS gives this process no notification center (it is not an app bundle); nothing was shown");
            return;
        };
        // Pruned and inserted here, on the main thread, so no post can forget
        // another's target before macOS has delivered it.
        let shown: HashSet<String> = center
            .deliveredNotifications()
            .iter()
            .filter_map(|n| n.identifier().map(|i| i.to_string()))
            .collect();
        {
            let mut targets = targets();
            let pruned = targets.prune(&shown);
            let evicted = targets.insert(id.clone(), target);
            if evicted > 0 {
                log::warn!(
                    "notices: {evicted} older notices can no longer open their target; over {MAX_TARGETS} were never dismissed"
                );
            }
            log::info!(
                "notices: {pruned} dismissed forgotten, {} can be clicked",
                targets.len()
            );
        }
        // Again here: the center holds one delegate, so ours is put back should
        // anything have replaced it since launch.
        hear_clicks(mtm, &center);
        let notice = NSUserNotification::new();
        notice.setIdentifier(Some(&NSString::from_str(&id)));
        notice.setTitle(Some(&NSString::from_str(&title)));
        if !body.is_empty() {
            notice.setInformativeText(Some(&NSString::from_str(&body)));
        }
        center.deliverNotification(&notice);
        log::info!("notices: handed one to macOS");
    })
    .map_err(|e| format!("the notice could not reach the main thread: {e}"))
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFDictionaryGetValue(dict: *const c_void, key: *const c_void) -> *const c_void;
    fn CFStringCreateWithCString(
        alloc: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> *const c_void;
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(boolean: *const c_void) -> u8;
    fn CFRelease(cf: *const c_void);
}

/// `kCGEventSourceStateCombinedSessionState`.
const COMBINED_SESSION_STATE: i32 = 0;
/// `kCGAnyInputEventType`: keyboard, mouse or tablet.
const ANY_INPUT_EVENT: u32 = !0;
/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;
/// The session dictionary key present while the screen is locked.
const SCREEN_LOCKED_KEY: &CStr = c"CGSSessionScreenIsLocked";

/// Milliseconds since the person last used a keyboard, mouse or tablet.
pub fn idle_ms() -> u64 {
    // SAFETY: a plain C call with valid constant arguments.
    let seconds =
        unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) };
    if seconds.is_finite() && seconds > 0.0 {
        // WHY: seconds of idle time fit u64 milliseconds for any real session.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ms = (seconds * 1000.0) as u64;
        ms
    } else {
        0
    }
}

/// Whether this login session's screen is locked.
pub fn screen_locked() -> bool {
    // SAFETY: each CF object created or copied here is released once, and a
    // null return is checked before use.
    unsafe {
        let session = CGSessionCopyCurrentDictionary();
        if session.is_null() {
            return false;
        }
        let key = CFStringCreateWithCString(std::ptr::null(), SCREEN_LOCKED_KEY.as_ptr(), UTF8);
        let locked = if key.is_null() {
            false
        } else {
            let value = CFDictionaryGetValue(session, key);
            CFRelease(key);
            // The key is present only while locked; a boolean says which.
            !value.is_null()
                && (CFGetTypeID(value) != CFBooleanGetTypeID() || CFBooleanGetValue(value) != 0)
        };
        CFRelease(session);
        locked
    }
}
