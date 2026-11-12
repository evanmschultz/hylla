//! Making this app the active one, or drawing the eye to it. Every call that
//! can do it is here, and a build that runs unseen (`notices::runs_unseen`)
//! makes none of them: an active test app puts its window over the
//! developer's work, and his window manager follows it to the workspace it is
//! parked on, moving his screen. A window kept over every other, or a dock
//! icon bouncing, pulls at him the same way. Such a build still shows its
//! windows; it only never asks to be in front.

/// Whether the build named `identifier` may make itself the active app.
#[must_use]
pub fn may_activate(identifier: &str) -> bool {
    !crate::notices::runs_unseen(identifier)
}

/// The bundle id this process runs under, else `compiled`, the identifier the
/// build was compiled with. They differ when a suite wraps the compiled app in
/// a bundle of its own id (`app.hylla.test.bg-<test>-<hash>-<n>`), and the wrapper's id is
/// the one that says whether this run is a test: read by the compiled id alone,
/// such a launch would activate itself and show native dialogs.
#[must_use]
pub fn launch_identity(compiled: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        let bundled = objc2_foundation::NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string())
            .filter(|id| !id.is_empty());
        if let Some(id) = bundled {
            return id;
        }
    }
    compiled.to_owned()
}

/// The log line naming the identity this launch runs under and whether it may
/// come forward: the one account a suite has of which identity a wrapped
/// launch took, since macOS keeps a background launch out of the front either
/// way.
#[must_use]
pub fn launch_line(identifier: &str) -> String {
    if may_activate(identifier) {
        format!("focus: {identifier} may come forward")
    } else {
        format!("focus: {identifier} runs unseen")
    }
}

/// Runs `raise` when the build named `identifier` [`may_activate`]. Returns
/// whether it ran.
///
/// # Errors
/// What `raise` returns.
pub fn raise_unless_unseen<E>(
    identifier: &str,
    raise: impl FnOnce() -> Result<(), E>,
) -> Result<bool, E> {
    if !may_activate(identifier) {
        log::info!("focus: a build that runs unseen never brings itself forward");
        return Ok(false);
    }
    raise().map(|()| true)
}

/// What the functions here do to a window. A trait so a test can watch which
/// calls they make through the functions themselves: a test process has no
/// window to watch come forward. Each method is one window call, no more.
pub trait Window {
    /// The identifier of the build the window belongs to.
    fn build_identifier(&self) -> String;
    /// Shows it, without making the app active.
    ///
    /// # Errors
    /// The window could not be shown.
    fn show_window(&self) -> tauri::Result<()>;
    /// Takes it out of the Dock when it is minimised, without making the app
    /// active.
    ///
    /// # Errors
    /// The window could not be restored.
    fn unminimize_window(&self) -> tauri::Result<()>;
    /// Makes it the key window of the active app.
    ///
    /// # Errors
    /// The window could not be focused.
    fn make_key(&self) -> tauri::Result<()>;
    /// Keeps it over every other window, or not.
    ///
    /// # Errors
    /// The window's level could not be set.
    fn keep_on_top(&self, on_top: bool) -> tauri::Result<()>;
    /// Bounces the dock icon once.
    ///
    /// # Errors
    /// The request could not be made.
    fn bounce_dock(&self) -> tauri::Result<()>;
}

impl<R: tauri::Runtime> Window for tauri::WebviewWindow<R> {
    fn build_identifier(&self) -> String {
        use tauri::Manager as _;
        launch_identity(&self.app_handle().config().identifier)
    }
    fn show_window(&self) -> tauri::Result<()> {
        self.show()
    }
    fn unminimize_window(&self) -> tauri::Result<()> {
        self.unminimize()
    }
    fn make_key(&self) -> tauri::Result<()> {
        self.set_focus()
    }
    fn keep_on_top(&self, on_top: bool) -> tauri::Result<()> {
        self.set_always_on_top(on_top)
    }
    fn bounce_dock(&self) -> tauri::Result<()> {
        self.request_user_attention(Some(tauri::UserAttentionType::Informational))
    }
}

/// Shows `window` and, unless the build runs unseen, makes it the key window
/// of the active app.
///
/// # Errors
/// The window could not be shown or focused.
pub fn bring_forward(window: &impl Window) -> tauri::Result<()> {
    window.show_window()?;
    raise_unless_unseen(&window.build_identifier(), || window.make_key()).map(|_| ())
}

/// Brings `window` back for a question the person must answer there: out of
/// the Dock when minimised, shown, in front of the app's other windows, and,
/// unless the build runs unseen, the key window of the active app. A minimised
/// window, or one behind Settings, would hold the question where nobody sees
/// it.
///
/// # Errors
/// The window could not be restored, shown or focused.
pub fn bring_back(window: &impl Window) -> tauri::Result<()> {
    window.unminimize_window()?;
    bring_forward(window)
}

/// Keeps `window` over the app's main window, unless the build runs unseen:
/// there it would sit over the developer's own windows too.
///
/// # Errors
/// The window's level could not be set.
pub fn float_over_main(window: &impl Window) -> tauri::Result<()> {
    window.keep_on_top(may_activate(&window.build_identifier()))
}

/// Bounces the dock icon, unless the build runs unseen. Returns whether it
/// bounced.
///
/// # Errors
/// The request could not be made.
pub fn call_attention(window: &impl Window) -> tauri::Result<bool> {
    raise_unless_unseen(&window.build_identifier(), || window.bounce_dock())
}

/// The page's way to bring its own window forward, under the same rule.
#[tauri::command]
pub fn focus_this_window(window: tauri::WebviewWindow) -> Result<(), String> {
    bring_forward(&window).map_err(|e| e.to_string())
}

/// The page's way to bounce the dock icon, under the same rule.
#[tauri::command]
pub fn call_attention_to_window(window: tauri::WebviewWindow) -> Result<(), String> {
    call_attention(&window)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What [`at_launch`] sets on an app as it is built. A trait for the same
/// reason as [`Window`].
pub trait Launch: Sized {
    /// Whether finishing the launch makes the app active over the others.
    #[must_use]
    fn activate_at_launch(self, activate: bool) -> Self;
}

impl<R: tauri::Runtime> Launch for tauri::Builder<R> {
    fn activate_at_launch(self, activate: bool) -> Self {
        #[cfg(target_os = "macos")]
        {
            self.activate_ignoring_other_apps(activate)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = activate; // WHY: only macOS activates an app at launch.
            self
        }
    }
}

/// `builder` set to activate at launch only when the build named `identifier`
/// [`may_activate`]. Left alone, AppKit's launch makes the app active over
/// whatever the developer has in front, `open -g` or not.
#[must_use]
pub fn at_launch<B: Launch>(builder: B, identifier: &str) -> B {
    builder.activate_at_launch(may_activate(identifier))
}

/// Whether macOS lets the app become active and gives it a Dock icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Never active, no Dock icon: AppKit's `Prohibited`.
    Prohibited,
    /// A regular app with a Dock icon.
    Regular,
}

/// What [`hold_at_launch`] and [`release_after_launch`] set on a built app.
/// A trait for the same reason as [`Window`].
pub trait Activation {
    /// The policy the runtime applies as AppKit finishes the launch. Only
    /// before the event loop runs.
    fn policy_at_launch(&mut self, policy: Policy);
    /// The policy, applied at once. Only once the launch has finished.
    ///
    /// # Errors
    /// The runtime could not be told, or AppKit refused the policy.
    fn policy_now(&self, policy: Policy) -> Result<(), ReleaseError>;
    /// What AppKit itself reports of the app now.
    ///
    /// # Errors
    /// AppKit could not be read.
    fn read_back(&self) -> Result<ReadBack, String>;
}

/// What AppKit reports of a running app: the policy it holds and its menu
/// bar. A regular app with no main menu shows an empty menu bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadBack {
    /// `NSApplicationActivationPolicy`'s raw value: 0 regular, 1 accessory,
    /// 2 prohibited.
    pub policy: isize,
    /// The items of `NSApp.mainMenu`; `None` when it has none.
    pub menu_items: Option<isize>,
}

impl ReadBack {
    /// A regular app whose menu bar has something in it.
    #[must_use]
    pub fn is_regular_with_menu(&self) -> bool {
        self.policy == 0 && self.menu_items.is_some_and(|n| n > 0)
    }
}

/// The log line naming what a released build read back; a suite that runs
/// the app asserts it, so it is the account of the app's own state.
#[must_use]
pub fn read_back_line(identifier: &str, read: &ReadBack) -> String {
    format!(
        "focus: {identifier} reads back activation policy {} and a main menu of {} items",
        read.policy,
        read.menu_items.map_or("no".to_owned(), |n| n.to_string())
    )
}

/// Why [`release_after_launch`] did not leave a regular app with a menu bar.
#[derive(Debug)]
pub enum ReleaseError {
    /// The runtime could not be told.
    Runtime(tauri::Error),
    /// The native call could not be made, or its readback did not match.
    Native(String),
    /// AppKit could not be read, or read back something other than a regular
    /// app with a main menu.
    NotRegular(String),
}

impl std::fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Runtime(e) => write!(f, "the activation policy was not set: {e}"),
            Self::Native(why) | Self::NotRegular(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ReleaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Runtime(e) => Some(e),
            Self::Native(_) | Self::NotRegular(_) => None,
        }
    }
}

impl<R: tauri::Runtime> Activation for tauri::App<R> {
    fn policy_at_launch(&mut self, policy: Policy) {
        #[cfg(target_os = "macos")]
        {
            if let Err(e) = appkit_policy_now(policy, "hold-before-run") {
                log::error!("focus: {e}");
            }
            self.set_activation_policy(macos_policy(policy));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = policy; // WHY: only macOS activates an app as its launch finishes.
    }
    fn policy_now(&self, policy: Policy) -> Result<(), ReleaseError> {
        #[cfg(target_os = "macos")]
        {
            // One native call preserves its BOOL while readback proves the policy.
            appkit_policy_now(policy, "release-in-setup")
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = policy; // WHY: as in `policy_at_launch`.
            Ok(())
        }
    }
    fn read_back(&self) -> Result<ReadBack, String> {
        #[cfg(target_os = "macos")]
        {
            appkit_read_back()
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err("only macOS holds an app through its launch".to_owned())
        }
    }
}

/// AppKit's own account of the app: `NSApp.activationPolicy` and the items of
/// `NSApp.mainMenu`.
#[cfg(target_os = "macos")]
fn appkit_read_back() -> Result<ReadBack, String> {
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, MainThreadMarker};
    if MainThreadMarker::new().is_none() {
        return Err("AppKit is read only on the main thread".to_owned());
    }
    let class = AnyClass::get(c"NSApplication").ok_or("AppKit has no NSApplication")?;
    // SAFETY: on the main thread, checked above; `sharedApplication` returns
    // the app tao made, `activationPolicy` an NSInteger, `mainMenu` an NSMenu
    // or nil, and `numberOfItems` an NSInteger.
    unsafe {
        let app: *mut AnyObject = msg_send![class, sharedApplication];
        if app.is_null() {
            return Err("NSApplication has no shared application".to_owned());
        }
        let policy: isize = msg_send![app, activationPolicy];
        let menu: *mut AnyObject = msg_send![app, mainMenu];
        let menu_items = if menu.is_null() {
            None
        } else {
            Some(msg_send![menu, numberOfItems])
        };
        Ok(ReadBack { policy, menu_items })
    }
}

/// Readback proves the requested policy. Keep the setter result for diagnosis;
/// do not repeat the setter or bring the app forward.
#[cfg(target_os = "macos")]
fn appkit_policy_now(policy: Policy, position: &str) -> Result<(), ReleaseError> {
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{msg_send, MainThreadMarker};
    let main_thread = MainThreadMarker::new().is_some();
    eprintln!(
        "focus: native-policy position={position} requested={policy:?} main_thread={main_thread} thread={:?} before={:?}",
        std::thread::current().id(),
        appkit_read_back()
    );
    if !main_thread {
        return Err(ReleaseError::Native(format!(
            "focus: {position}: the activation policy requires the main thread"
        )));
    }
    let class = AnyClass::get(c"NSApplication")
        .ok_or_else(|| ReleaseError::Native("AppKit has no NSApplication".to_owned()))?;
    let value: isize = match policy {
        Policy::Regular => 0,
        Policy::Prohibited => 2,
    };
    // SAFETY: the main thread is checked above. The shared application is
    // checked for nil; the setter takes NSInteger and returns BOOL.
    let (accepted, running) = unsafe {
        let app: *mut AnyObject = msg_send![class, sharedApplication];
        if app.is_null() {
            return Err(ReleaseError::Native(
                "NSApplication has no shared application".to_owned(),
            ));
        }
        let running: Bool = msg_send![app, isRunning];
        let accepted: Bool = msg_send![app, setActivationPolicy: value];
        (accepted.as_bool(), running.as_bool())
    };
    let read = appkit_read_back();
    eprintln!(
        "focus: native-policy position={position} requested={policy:?} accepted={accepted} main_thread={main_thread} is_running={running} immediate={read:?}"
    );
    native_policy_result(policy, position, accepted, read)
}

#[cfg(any(target_os = "macos", test))]
fn native_policy_result(
    policy: Policy,
    position: &str,
    accepted: bool,
    read: Result<ReadBack, String>,
) -> Result<(), ReleaseError> {
    let read = read.map_err(|why| {
        ReleaseError::Native(format!(
            "focus: {position}: activation policy readback failed: {why}"
        ))
    })?;
    let expected = match policy {
        Policy::Regular => 0,
        Policy::Prohibited => 2,
    };
    if read.policy != expected {
        return Err(ReleaseError::Native(format!(
            "focus: {position}: requested {policy:?} ({expected}), read back {}; setActivationPolicy accepted={accepted}",
            read.policy
        )));
    }
    if !accepted {
        log::warn!(
            "focus: {position}: setActivationPolicy returned NO for requested {policy:?} ({expected}); readback {} matches",
            read.policy
        );
    }
    Ok(())
}

/// A later lifecycle read distinguishes an immediate success from an overwrite.
/// It never changes policy or brings the app forward.
pub fn observe_ready(identifier: &str) {
    #[cfg(target_os = "macos")]
    if !may_activate(identifier) {
        eprintln!(
            "focus: native-policy position=run-ready identifier={identifier} main_thread={} read={:?}",
            objc2::MainThreadMarker::new().is_some(),
            appkit_read_back()
        );
    }
    #[cfg(not(target_os = "macos"))]
    let _ = identifier;
}

#[cfg(target_os = "macos")]
fn macos_policy(policy: Policy) -> tauri::ActivationPolicy {
    match policy {
        Policy::Prohibited => tauri::ActivationPolicy::Prohibited,
        Policy::Regular => tauri::ActivationPolicy::Regular,
    }
}

/// Holds a build that runs unseen out of the activation its launch asks for.
/// Call between `build` and `run`. Returns whether it held it.
///
/// WHY: AppKit's launch asks WindowServer to bring the app in front, and tao's
/// `applicationDidFinishLaunching` asks again (`activateIgnoringOtherApps`,
/// whatever [`at_launch`] said; `false` only stops it ignoring other apps).
/// macOS usually denies a request from an app launched with `open -g`, but not
/// always, and when one is granted the developer's window manager follows the
/// app to the workspace its windows are parked on, moving his screen. AppKit
/// does not activate a `Prohibited` app. The requests are still sent: held,
/// WindowServer rejects each one, where unheld it judged the app frontable.
/// Setup is too late: tao runs it after both.
pub fn hold_at_launch(app: &mut impl Activation, identifier: &str) -> bool {
    if may_activate(identifier) {
        return false;
    }
    app.policy_at_launch(Policy::Prohibited);
    true
}

/// Makes a build [`hold_at_launch`] held a regular app again, with its Dock
/// icon. Call first thing in setup: tao runs setup on the main thread right
/// after its launch-time activation, within the same
/// `applicationDidFinishLaunching`. The native setter runs on the main thread
/// before any window shows (config windows are created hidden just before
/// setup), and its BOOL reports acceptance. The policy is then read back from
/// AppKit with the menu bar: an app left held has no Dock icon and an empty
/// menu bar. Returns whether it changed anything.
///
/// # Errors
/// The runtime could not be told, or AppKit read back no regular app with a
/// main menu.
pub fn release_after_launch(app: &impl Activation, identifier: &str) -> Result<bool, ReleaseError> {
    if may_activate(identifier) {
        return Ok(false);
    }
    app.policy_now(Policy::Regular)?;
    let read = app.read_back().map_err(|e| {
        ReleaseError::NotRegular(format!(
            "focus: {identifier}: AppKit could not be read: {e}"
        ))
    })?;
    let line = read_back_line(identifier, &read);
    if !read.is_regular_with_menu() {
        return Err(ReleaseError::NotRegular(format!(
            "{line}; a released build must be a regular app (0) with a main menu"
        )));
    }
    log::info!("{line}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    const LANE: &str = "app.hylla.test.carddrop";
    const SHOWN: [&str; 2] = ["app.hylla", "app.hylla.dev"];

    /// A window that records each call made on it.
    struct Seen {
        identifier: &'static str,
        calls: RefCell<Vec<String>>,
    }

    impl Seen {
        fn new(identifier: &'static str) -> Self {
            Self {
                identifier,
                calls: RefCell::new(Vec::new()),
            }
        }
        fn record(&self, call: &str) -> tauri::Result<()> {
            self.calls.borrow_mut().push(call.to_owned());
            Ok(())
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Window for Seen {
        fn build_identifier(&self) -> String {
            self.identifier.to_owned()
        }
        fn show_window(&self) -> tauri::Result<()> {
            self.record("show")
        }
        fn unminimize_window(&self) -> tauri::Result<()> {
            self.record("unminimize")
        }
        fn make_key(&self) -> tauri::Result<()> {
            self.record("make key")
        }
        fn keep_on_top(&self, on_top: bool) -> tauri::Result<()> {
            self.record(&format!("on top {on_top}"))
        }
        fn bounce_dock(&self) -> tauri::Result<()> {
            self.record("bounce dock")
        }
    }

    /// An app builder that records what it is told about activating.
    #[derive(Debug, PartialEq)]
    struct Launched(Option<bool>);

    impl Launch for Launched {
        fn activate_at_launch(self, activate: bool) -> Self {
            Self(Some(activate))
        }
    }

    /// A built app that records each policy it is given, and when, and reads
    /// back `read`, else a regular app with a menu of five items.
    #[derive(Default)]
    struct Held {
        calls: RefCell<Vec<(&'static str, Policy)>>,
        fail_now: bool,
        native_accepted: Option<bool>,
        read: Option<Result<ReadBack, String>>,
    }

    const REGULAR_WITH_MENU: ReadBack = ReadBack {
        policy: 0,
        menu_items: Some(5),
    };

    impl Activation for Held {
        fn policy_at_launch(&mut self, policy: Policy) {
            self.calls.borrow_mut().push(("at launch", policy));
        }
        fn policy_now(&self, policy: Policy) -> Result<(), ReleaseError> {
            self.calls.borrow_mut().push(("now", policy));
            if self.fail_now {
                return Err(ReleaseError::Runtime(tauri::Error::FailedToReceiveMessage));
            }
            native_policy_result(
                policy,
                "release-in-setup",
                self.native_accepted.unwrap_or(true),
                self.read_back(),
            )
        }
        fn read_back(&self) -> Result<ReadBack, String> {
            self.read.clone().unwrap_or(Ok(REGULAR_WITH_MENU))
        }
    }

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_lane_test_build_never_brings_itself_forward() {
        let mut raised = false;
        let ran = raise_unless_unseen(LANE, || {
            raised = true;
            Ok::<(), ()>(())
        });
        assert_eq!(ran, Ok(false));
        assert!(!raised, "a test build asked to be the active app");
        assert!(!may_activate(LANE));
    }

    #[test]
    fn the_real_app_brings_itself_forward_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let mut raised = false;
            let ran = raise_unless_unseen(shown, || {
                raised = true;
                Ok::<(), ()>(())
            });
            assert_eq!(ran, Ok(!driven), "{shown}");
            assert_eq!(raised, !driven, "{shown}");
            assert_eq!(may_activate(shown), !driven, "{shown}");
        }
    }

    #[test]
    fn a_failed_raise_is_passed_up() {
        let ran = raise_unless_unseen("app.hylla", || Err("no window"));
        if cfg!(feature = "wdio") {
            assert_eq!(ran, Ok(false));
        } else {
            assert_eq!(ran, Err("no window"));
        }
    }

    #[test]
    fn bring_forward_shows_a_test_build_and_never_makes_it_key() {
        let window = Seen::new(LANE);
        bring_forward(&window).expect("brought forward");
        assert_eq!(window.calls(), strs(&["show"]));
    }

    #[test]
    fn bring_forward_makes_the_real_app_key_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            bring_forward(&window).expect("brought forward");
            let want: &[&str] = if driven {
                &["show"]
            } else {
                &["show", "make key"]
            };
            assert_eq!(window.calls(), strs(want), "{shown}");
        }
    }

    #[test]
    fn bring_back_restores_and_shows_a_test_build_and_never_makes_it_key() {
        let window = Seen::new(LANE);
        bring_back(&window).expect("brought back");
        assert_eq!(window.calls(), strs(&["unminimize", "show"]));
    }

    #[test]
    fn bring_back_restores_shows_and_makes_the_real_app_key_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            bring_back(&window).expect("brought back");
            let want: &[&str] = if driven {
                &["unminimize", "show"]
            } else {
                &["unminimize", "show", "make key"]
            };
            assert_eq!(window.calls(), strs(want), "{shown}");
        }
    }

    #[test]
    fn a_test_build_window_never_floats_over_the_others() {
        let window = Seen::new(LANE);
        float_over_main(&window).expect("level set");
        assert_eq!(window.calls(), strs(&["on top false"]));
    }

    #[test]
    fn the_real_app_settings_window_floats_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            float_over_main(&window).expect("level set");
            assert_eq!(
                window.calls(),
                vec![format!("on top {}", !driven)],
                "{shown}"
            );
        }
    }

    #[test]
    fn a_test_build_never_bounces_the_dock() {
        let window = Seen::new(LANE);
        assert!(!call_attention(&window).expect("asked"));
        assert_eq!(window.calls(), Vec::<String>::new());
    }

    #[test]
    fn the_real_app_bounces_the_dock_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let window = Seen::new(shown);
            assert_eq!(call_attention(&window).expect("asked"), !driven, "{shown}");
            let want: &[&str] = if driven { &[] } else { &["bounce dock"] };
            assert_eq!(window.calls(), strs(want), "{shown}");
        }
    }

    /// Lane and suite wrapper identities must suppress activation even when
    /// the wrapped binary was compiled with the real app's identifier.
    const UNSEEN: [&str; 3] = [LANE, "app.hylla.test.shared", "app.hylla.test.bg-49651"];

    #[test]
    fn a_test_build_is_told_not_to_activate_at_launch() {
        for unseen in UNSEEN {
            assert_eq!(
                at_launch(Launched(None), unseen),
                Launched(Some(false)),
                "{unseen}"
            );
        }
    }

    #[test]
    fn the_real_app_activates_at_launch_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            assert_eq!(
                at_launch(Launched(None), shown),
                Launched(Some(!driven)),
                "{shown}"
            );
        }
    }

    #[test]
    fn a_test_build_is_held_through_its_launch_then_made_regular() {
        for unseen in UNSEEN {
            let mut app = Held::default();
            assert!(hold_at_launch(&mut app, unseen), "{unseen}");
            assert_eq!(
                release_after_launch(&app, unseen).ok(),
                Some(true),
                "{unseen}"
            );
            assert_eq!(
                app.calls.into_inner(),
                [("at launch", Policy::Prohibited), ("now", Policy::Regular)],
                "{unseen}"
            );
        }
    }

    #[test]
    fn the_real_app_is_never_held_unless_driven() {
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let mut app = Held::default();
            assert_eq!(hold_at_launch(&mut app, shown), driven, "{shown}");
            assert_eq!(
                release_after_launch(&app, shown).ok(),
                Some(driven),
                "{shown}"
            );
            let want: &[(&str, Policy)] = if driven {
                &[("at launch", Policy::Prohibited), ("now", Policy::Regular)]
            } else {
                &[]
            };
            assert_eq!(app.calls.into_inner(), want, "{shown}");
        }
    }

    /// A held app the runtime cannot release has no Dock icon: setup fails.
    #[test]
    fn a_failed_release_is_passed_up() {
        let app = Held {
            fail_now: true,
            ..Held::default()
        };
        assert!(matches!(
            release_after_launch(&app, LANE),
            Err(ReleaseError::Runtime(_))
        ));
    }

    #[test]
    fn native_rejection_with_a_matching_readback_succeeds() {
        let app = Held {
            native_accepted: Some(false),
            read: Some(Ok(REGULAR_WITH_MENU)),
            ..Held::default()
        };
        release_after_launch(&app, LANE).expect("the requested policy is in effect");
        assert_eq!(app.calls.into_inner(), [("now", Policy::Regular)]);
    }

    #[test]
    fn native_rejection_with_a_mismatched_readback_fails() {
        let app = Held {
            native_accepted: Some(false),
            read: Some(Ok(ReadBack {
                policy: 2,
                menu_items: Some(6),
            })),
            ..Held::default()
        };
        assert!(release_after_launch(&app, LANE).is_err());
    }

    #[test]
    fn native_acceptance_does_not_replace_the_readback_guard() {
        let app = Held {
            native_accepted: Some(true),
            read: Some(Ok(ReadBack {
                policy: 2,
                menu_items: Some(6),
            })),
            ..Held::default()
        };
        assert!(matches!(
            release_after_launch(&app, LANE),
            Err(ReleaseError::Native(_))
        ));
    }

    /// A released build AppKit reads back held, as an accessory, with no main
    /// menu or an empty one, or not at all, fails setup.
    #[test]
    fn a_release_appkit_reads_back_wrong_is_passed_up() {
        for (name, read) in [
            (
                "held",
                Ok(ReadBack {
                    policy: 2,
                    menu_items: Some(5),
                }),
            ),
            (
                "accessory",
                Ok(ReadBack {
                    policy: 1,
                    menu_items: Some(5),
                }),
            ),
            (
                "no menu",
                Ok(ReadBack {
                    policy: 0,
                    menu_items: None,
                }),
            ),
            (
                "empty menu",
                Ok(ReadBack {
                    policy: 0,
                    menu_items: Some(0),
                }),
            ),
            ("unreadable", Err("no AppKit".to_owned())),
        ] {
            let policy_matches = read.as_ref().is_ok_and(|read| read.policy == 0);
            let app = Held {
                read: Some(read),
                ..Held::default()
            };
            let error = release_after_launch(&app, LANE).expect_err(name);
            if policy_matches {
                assert!(matches!(error, ReleaseError::NotRegular(_)), "{name}");
            } else {
                assert!(matches!(error, ReleaseError::Native(_)), "{name}");
            }
        }
    }

    #[test]
    fn the_read_back_line_names_the_policy_and_the_menu() {
        assert_eq!(
            read_back_line(LANE, &REGULAR_WITH_MENU),
            format!("focus: {LANE} reads back activation policy 0 and a main menu of 5 items")
        );
        let none = ReadBack {
            policy: 2,
            menu_items: None,
        };
        assert_eq!(
            read_back_line(LANE, &none),
            format!("focus: {LANE} reads back activation policy 2 and a main menu of no items")
        );
    }

    #[test]
    fn the_launch_line_names_the_identity_and_whether_it_runs_unseen() {
        for unseen in UNSEEN {
            assert_eq!(launch_line(unseen), format!("focus: {unseen} runs unseen"));
        }
        let driven = cfg!(feature = "wdio");
        for shown in SHOWN {
            let want = if driven {
                "runs unseen"
            } else {
                "may come forward"
            };
            assert_eq!(launch_line(shown), format!("focus: {shown} {want}"));
        }
    }

    /// A test binary runs as no bundle, so the compiled identifier stands.
    #[test]
    fn an_unbundled_process_keeps_its_compiled_identifier() {
        for id in SHOWN.iter().chain(&UNSEEN) {
            assert_eq!(launch_identity(id), *id);
        }
    }

    fn files(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                files(&path, exts, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
            {
                out.push(path);
            }
        }
    }

    /// `text` without any whitespace: Rust lets a call be spelled `.show ()`
    /// or `. show(`, and each is the same call.
    fn compact(text: &str) -> String {
        text.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// Lines of the files under `dir` holding any of `calls`, whitespace
    /// ignored, apart from the files `allowed` names.
    fn callers(dir: &Path, exts: &[&str], calls: &[&str], allowed: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        files(dir, exts, &mut found);
        assert!(!found.is_empty(), "no source read under {}", dir.display());
        let calls: Vec<String> = calls.iter().map(|c| compact(c)).collect();
        let mut hits = Vec::new();
        for path in found {
            let name = path.to_string_lossy();
            if allowed.iter().any(|a| name.ends_with(a)) {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("source");
            for (n, line) in text.lines().enumerate() {
                let line_compact = compact(line);
                if calls.iter().any(|c| line_compact.contains(c.as_str())) {
                    hits.push(format!("{name}:{}: {}", n + 1, line.trim()));
                }
            }
        }
        hits
    }

    /// Every way the backend can make the app active or pull the eye to it,
    /// in each spelling: a method call, a path call such as
    /// `WebviewWindow::set_focus(&w)`, a builder flag, and AppKit's own
    /// selectors through objc2 or `msg_send!`.
    const BACKEND_CALLS: [&str; 15] = [
        "set_focus(",
        "activate_ignoring_other_apps(",
        "activation_policy(",
        "activateIgnoringOtherApps",
        "activateWithOptions",
        ".activate(",
        "::activate(",
        "activate]",
        "activate:",
        "request_user_attention(",
        "requestUserAttention",
        "always_on_top(",
        "makeKeyAndOrderFront",
        "orderFrontRegardless",
        "UserAttentionType",
    ];

    /// The scan finds each spelling it lists: a scan that matched nothing it
    /// was handed would pass any source.
    #[test]
    fn the_backend_scan_sees_every_spelling() {
        let dir = tempfile::tempdir().expect("dir");
        let samples = [
            "w.set_focus()",
            "tauri::WebviewWindow::set_focus(&w)",
            "builder.activate_ignoring_other_apps(true)",
            "app.handle().set_activation_policy(ActivationPolicy::Regular)",
            "app.activateIgnoringOtherApps(true)",
            "running.activateWithOptions(opts)",
            "NSApplication::sharedApplication(mtm).activate()",
            "NSApplication::activate(&app)",
            "msg_send![app, activate]",
            "msg_send![app, activate: true]",
            "w.request_user_attention(None)",
            "app.requestUserAttention(kind)",
            "WebviewWindowBuilder::new(a, l, u).always_on_top(true)",
            "w.makeKeyAndOrderFront(None)",
            "w.orderFrontRegardless()",
        ];
        for (i, sample) in samples.iter().enumerate() {
            std::fs::write(dir.path().join(format!("s{i}.rs")), sample).expect("sample");
        }
        let hits = callers(dir.path(), &["rs"], &BACKEND_CALLS, &[]);
        assert_eq!(hits.len(), samples.len(), "{}", hits.join("\n"));
    }

    /// Every such call goes through this module, so the rule above covers
    /// each one.
    #[test]
    fn nothing_in_the_backend_activates_the_app_but_this_module() {
        let src = Path::new(hylla_config::source_root::test_package_dir_str()).join("src");
        let hits = callers(&src, &["rs"], &BACKEND_CALLS, &["src/focus.rs"]);
        assert!(
            hits.is_empty(),
            "activates the app outside focus.rs:\n{}",
            hits.join("\n")
        );
    }

    /// Every way the backend can put a window or a dialog in front: a native
    /// dialog (shown or blocking), showing a window, which on macOS orders it
    /// front and makes it key, and a window builder told to be visible or
    /// focused as it is created, which tao does with `makeKeyAndOrderFront`.
    const SHOW_CALLS: [&str; 8] = [
        "dialog()",
        "MessageDialog",
        ".show(",
        "::show(",
        "blocking_show(",
        "set_visible(",
        ".visible(true)",
        ".focused(true)",
    ];

    /// The calls of [`SHOW_CALLS`] outside this module, each gated: `(file,
    /// line, why)`. A line listed here that is gone fails too, so the list
    /// never outlives the call it excuses.
    const GATED_SHOWS: [(&str, &str, &str); 5] = [
        (
            "src/notices/mod.rs",
            ".show()",
            "a system notice off macOS, posted only through post_unless_unseen",
        ),
        (
            "src/refusal.rs",
            "use tauri_plugin_dialog::{DialogExt, MessageDialogKind};",
            "the native dialog's import",
        ),
        (
            "src/refusal.rs",
            ".dialog()",
            "only for DialogMode::Native, which a build that runs unseen never gets",
        ),
        (
            "src/refusal.rs",
            ".kind(MessageDialogKind::Error)",
            "the same native dialog",
        ),
        (
            "src/refusal.rs",
            ".show(move |_| then()),",
            "the same native dialog",
        ),
    ];

    /// Lines of `hits` that no `(file, line)` of `gated` excuses, and the
    /// entries of `gated` no hit matched.
    fn ungated(hits: &[String], gated: &[(&str, &str, &str)]) -> (Vec<String>, Vec<String>) {
        let excuses = |hit: &str, (file, line, _): &(&str, &str, &str)| {
            hit.split_once(": ").is_some_and(|(at, text)| {
                text == *line && at.rsplit_once(':').is_some_and(|(f, _)| f.ends_with(file))
            })
        };
        let open = hits
            .iter()
            .filter(|h| !gated.iter().any(|g| excuses(h, g)))
            .cloned()
            .collect();
        let stale = gated
            .iter()
            .filter(|g| !hits.iter().any(|h| excuses(h, g)))
            .map(|(f, l, _)| format!("{f}: {l}"))
            .collect();
        (open, stale)
    }

    #[test]
    fn the_show_scan_sees_every_spelling_and_excuses_only_listed_lines() {
        let dir = tempfile::tempdir().expect("dir");
        let samples = [
            "app.dialog().message(t).show(|_| ())",
            "MessageDialogBuilder::new(d, t, m)",
            "w.show()",
            "WebviewWindow::show(&w)",
            "w.set_visible(true)",
            "w.show ()",
            "w . show(  )",
            "WebviewWindow:: show (&w)",
            "d.blocking_show()",
            "WebviewWindowBuilder::new(a, l, u).visible(true)",
            "    .visible( true )",
            "WebviewWindowBuilder::new(a, l, u).focused(true)",
            "    .focused (true)",
        ];
        for (i, sample) in samples.iter().enumerate() {
            std::fs::write(dir.path().join(format!("s{i}.rs")), sample).expect("sample");
        }
        let hits = callers(dir.path(), &["rs"], &SHOW_CALLS, &[]);
        assert_eq!(hits.len(), samples.len(), "{}", hits.join("\n"));
        let gated = [("s2.rs", "w.show()", "a sample"), ("gone.rs", "x", "stale")];
        let (open, stale) = ungated(&hits, &gated);
        assert_eq!(open.len(), samples.len() - 1, "{open:#?}");
        assert!(open.iter().all(|h| !h.contains("s2.rs")), "{open:#?}");
        assert_eq!(stale, ["gone.rs: x"]);
    }

    /// No window or dialog comes forward in the backend but through this
    /// module or a call gated on the build running unseen.
    #[test]
    fn nothing_in_the_backend_shows_a_window_ungated() {
        let src = Path::new(hylla_config::source_root::test_package_dir_str()).join("src");
        let hits = callers(&src, &["rs"], &SHOW_CALLS, &["src/focus.rs"]);
        let (open, stale) = ungated(&hits, &GATED_SHOWS);
        assert!(
            open.is_empty(),
            "shows a window or dialog ungated, outside focus.rs:\n{}",
            open.join("\n")
        );
        assert!(stale.is_empty(), "excused lines that are gone: {stale:#?}");
    }

    /// AppKit makes an app active as it finishes launching unless told not
    /// to, so every app this crate builds is told through [`at_launch`].
    #[test]
    fn every_app_built_here_asks_before_activating_at_launch() {
        let src = Path::new(hylla_config::source_root::test_package_dir_str()).join("src");
        let own = ["src/focus.rs"];
        let builders = callers(&src, &["rs"], &["tauri::Builder::default()"], &own);
        assert!(!builders.is_empty(), "no app builder found to check");
        for call in [
            "focus::at_launch(",
            "focus::hold_at_launch(",
            "focus::release_after_launch(",
        ] {
            let asked = callers(&src, &["rs"], &[call], &own);
            assert_eq!(
                builders.len(),
                asked.len(),
                "built:\n{}\ncalling {call}:\n{}",
                builders.join("\n"),
                asked.join("\n")
            );
        }
    }

    /// The page cannot focus, float or bounce its window itself: its ways
    /// are `focus_this_window` and `call_attention_to_window`, under the same
    /// rule, and the permissions for the direct calls are never granted.
    #[test]
    fn nothing_in_the_page_pulls_a_window_forward_directly() {
        let app = Path::new(hylla_config::source_root::test_package_dir_str()).join("..");
        let mut hits: Vec<String> = callers(
            &app.join("src"),
            &["ts", "tsx"],
            &[
                ".setFocus(",
                "plugin:window|set_focus",
                "requestUserAttention",
                "plugin:window|request_user_attention",
                "setAlwaysOnTop",
                "plugin:window|set_always_on_top",
            ],
            &[],
        )
        .into_iter()
        .filter(|h| !h.contains(".test."))
        .collect();
        let caps =
            Path::new(hylla_config::source_root::test_package_dir_str()).join("capabilities");
        hits.extend(callers(
            &caps,
            &["json"],
            &[
                "allow-set-focus",
                "allow-request-user-attention",
                "allow-set-always-on-top",
            ],
            &[],
        ));
        assert!(
            hits.is_empty(),
            "the page can pull a window forward directly:\n{}",
            hits.join("\n")
        );
    }
}
