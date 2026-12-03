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

/// What [`hold_at_launch`] sets on a built app. A trait for the same reason
/// as [`Window`].
pub trait Activation {
    /// The policy the runtime applies as AppKit finishes the launch. Only
    /// before the event loop runs.
    fn policy_at_launch(&mut self, policy: Policy);
}

/// What [`try_release`] asks of the running app. A trait for the same reason
/// as [`Window`].
pub trait Release {
    /// The policy, applied at once. Only once the launch has finished.
    /// `position` names the try in the native-policy log line.
    ///
    /// # Errors
    /// The runtime could not be told, or AppKit refused the policy.
    fn policy_now(&self, policy: Policy, position: &str) -> Result<(), ReleaseError>;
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
    /// The thread for the later tries could not start, so the app would stay
    /// held.
    NoThread {
        identifier: String,
        source: std::io::Error,
    },
}

impl std::fmt::Display for ReleaseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Runtime(e) => write!(f, "the activation policy was not set: {e}"),
            Self::Native(why) | Self::NotRegular(why) => write!(f, "{why}"),
            Self::NoThread { identifier, source } => write!(
                f,
                "focus: {identifier}: no thread to release the held app: {source}"
            ),
        }
    }
}

impl std::error::Error for ReleaseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Runtime(e) => Some(e),
            Self::NoThread { source, .. } => Some(source),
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
}

/// AppKit itself, called on the main thread: the running app [`try_release`]
/// works on, in setup and on each later turn alike.
pub struct AppKit;

impl Release for AppKit {
    fn policy_now(&self, policy: Policy, position: &str) -> Result<(), ReleaseError> {
        #[cfg(target_os = "macos")]
        {
            // One native call preserves its BOOL while readback proves the policy.
            appkit_policy_now(policy, position)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (policy, position); // WHY: only macOS holds an app through its launch.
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

/// One call of the setter, then a read back: the read back proves the policy,
/// the BOOL is kept for diagnosis only. Never brings the app forward. A caller
/// that tries again calls this again, on a later run-loop turn.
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

/// How many times a held build asks AppKit to make it regular before it ends:
/// once in setup, then on later run-loop turns [`RELEASE_GAP`] apart, about
/// two seconds in all. A launch that is not settled yet settles within a few
/// turns; a refusal still there after two seconds is a lasting one, and the
/// app ends well inside the deadlines of the suites that launch it.
pub const RELEASE_TRIES: u32 = 40;

/// The wait between two later tries, spent on the helper thread, never on the
/// main thread.
pub const RELEASE_GAP: std::time::Duration = std::time::Duration::from_millis(50);

/// What one try of [`try_release`] left.
#[derive(Debug)]
pub enum Step {
    /// The app is regular with a menu bar; whether this build was held at all.
    Released(bool),
    /// AppKit still reads back a policy other than regular: try again on a
    /// later turn.
    Retry,
    /// The app cannot be released: it must end.
    Failed(ReleaseError),
}

/// The `position` of try `attempt` in the native-policy log line: setup's
/// try, then each later one with its number.
fn release_position(attempt: u32) -> String {
    if attempt == 0 {
        "release-in-setup".to_owned()
    } else {
        format!("release-retry attempt={attempt}")
    }
}

/// One try at making a build [`hold_at_launch`] held a regular app again, with
/// its Dock icon and menu bar. `attempt` 0 is setup's try. A build that may
/// activate was never held and is left alone.
///
/// Setup runs inside AppKit's `applicationDidFinishLaunching`, right after tao
/// held the app again there; under load AppKit refuses the switch in that same
/// callback and reads back the held policy. So when AppKit answered and reads
/// back any policy but regular, another try follows on a later turn, up to
/// [`RELEASE_TRIES`] in all. Anything else that fails (the runtime could not
/// be told, AppKit unreadable, a regular app with no menu bar) fails at once:
/// no later turn mends it.
pub fn try_release(app: &impl Release, identifier: &str, attempt: u32) -> Step {
    if may_activate(identifier) {
        return Step::Released(false);
    }
    let failed = match release_once(app, identifier, &release_position(attempt)) {
        Ok(()) => return Step::Released(true),
        Err(e) => e,
    };
    let answered = matches!(
        failed,
        ReleaseError::Native(_) | ReleaseError::NotRegular(_)
    );
    if !answered || !app.read_back().is_ok_and(|read| read.policy != 0) {
        return Step::Failed(failed);
    }
    let tries = attempt + 1;
    if tries < RELEASE_TRIES {
        return Step::Retry;
    }
    Step::Failed(ReleaseError::NotRegular(format!(
        "{failed}; still not a regular app after {tries} tries"
    )))
}

fn release_once(app: &impl Release, identifier: &str, position: &str) -> Result<(), ReleaseError> {
    app.policy_now(Policy::Regular, position)?;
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
    Ok(())
}

/// Starts making a build [`hold_at_launch`] held a regular app again. Call
/// first thing in setup, before any window shows (config windows are created
/// hidden just before setup). Setup makes the first try. When AppKit still
/// reads back a held policy, setup goes on and a helper thread posts each
/// later try to the main thread, so the release may come on a later run-loop
/// turn, after setup has returned. Once [`RELEASE_TRIES`] are spent it logs
/// why and calls `end`, which must end the app with a non-zero status.
///
/// # Errors
/// Setup's try failed in a way no later try can mend, or the thread for the
/// later tries could not start.
pub fn release_after_launch<R: tauri::Runtime>(
    app: &tauri::App<R>,
    identifier: &str,
    end: fn(&tauri::AppHandle<R>),
) -> Result<(), ReleaseError> {
    settle_in_setup(try_release(&AppKit, identifier, 0), identifier, || {
        let later = MainLoop {
            handle: app.handle().clone(),
            identifier: identifier.to_owned(),
            end,
        };
        std::thread::Builder::new()
            .name("focus-release".to_owned())
            .spawn(move || retry_on_later_turns(&later))
            .map(drop)
    })
}

/// What setup's try leaves for setup: done, failed, or the later tries
/// started by `start_later_tries`. A held app with no way to try again would
/// stay held, so a failed start fails setup.
fn settle_in_setup(
    step: Step,
    identifier: &str,
    start_later_tries: impl FnOnce() -> std::io::Result<()>,
) -> Result<(), ReleaseError> {
    match step {
        Step::Released(_) => Ok(()),
        Step::Failed(e) => Err(e),
        Step::Retry => start_later_tries().map_err(|e| ReleaseError::NoThread {
            identifier: identifier.to_owned(),
            source: e,
        }),
    }
}

/// The two edges of the later tries: the wait between two of them, and one
/// try posted onto the main loop. A trait, so the same
/// [`retry_on_later_turns`] runs in the app and in the unit tests.
trait LaterTurns {
    /// Waits before the next try, never on the main thread.
    fn wait(&self);
    /// Runs try `attempt` on a later turn of the main loop and hands back
    /// whether it asks for another. `None` when the main loop has ended: the
    /// app is quitting, the try never ran and nothing is left to release.
    fn try_on_main(&self, attempt: u32) -> Option<bool>;
}

/// The later tries, after setup's: each waits, then runs on the main loop,
/// until one releases the app or ends it, or the main loop is gone.
fn retry_on_later_turns(turns: &impl LaterTurns) {
    for attempt in 1..RELEASE_TRIES {
        turns.wait();
        if turns.try_on_main(attempt) != Some(true) {
            return;
        }
    }
}

/// One later try, on the main thread. A try that fails logs why and hands
/// the error to `end`. Returns whether to try again.
fn later_try(
    app: &impl Release,
    identifier: &str,
    attempt: u32,
    end: impl FnOnce(ReleaseError),
) -> bool {
    match try_release(app, identifier, attempt) {
        Step::Retry => true,
        Step::Released(_) => false,
        Step::Failed(e) => {
            log::error!("focus: {identifier}: the held app could not be released: {e}");
            eprintln!("focus: {identifier}: the held app could not be released: {e}");
            end(e);
            false
        }
    }
}

/// The app's own main loop: the wait runs on the helper thread, each try is
/// posted to the main thread and runs there on a later turn of the event loop.
struct MainLoop<R: tauri::Runtime> {
    handle: tauri::AppHandle<R>,
    identifier: String,
    end: fn(&tauri::AppHandle<R>),
}

impl<R: tauri::Runtime> LaterTurns for MainLoop<R> {
    fn wait(&self) {
        std::thread::sleep(RELEASE_GAP);
    }

    fn try_on_main(&self, attempt: u32) -> Option<bool> {
        let (done, finished) = std::sync::mpsc::sync_channel(1);
        let (on_main, id, end) = (self.handle.clone(), self.identifier.clone(), self.end);
        self.handle
            .run_on_main_thread(move || {
                let more = later_try(&AppKit, &id, attempt, |_| end(&on_main));
                let _ = done.send(more); // WHY: a gone receiver means the thread already left.
            })
            .ok()?;
        // A try dropped unrun means the event loop has ended.
        finished.recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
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
    /// back `read`, else a regular app with a menu of five items. With
    /// `answers`, each try takes the next one: the setter's BOOL and what
    /// AppKit reads back after it.
    #[derive(Default)]
    struct Held {
        calls: RefCell<Vec<(&'static str, Policy)>>,
        positions: RefCell<Vec<String>>,
        fail_now: bool,
        native_accepted: Option<bool>,
        read: Option<Result<ReadBack, String>>,
        answers: RefCell<std::collections::VecDeque<(bool, ReadBack)>>,
        answered: RefCell<Option<ReadBack>>,
    }

    const REGULAR_WITH_MENU: ReadBack = ReadBack {
        policy: 0,
        menu_items: Some(5),
    };

    const HELD_WITH_MENU: ReadBack = ReadBack {
        policy: 2,
        menu_items: Some(6),
    };

    impl Activation for Held {
        fn policy_at_launch(&mut self, policy: Policy) {
            self.calls.borrow_mut().push(("at launch", policy));
        }
    }

    impl Release for Held {
        fn policy_now(&self, policy: Policy, position: &str) -> Result<(), ReleaseError> {
            self.calls.borrow_mut().push(("now", policy));
            self.positions.borrow_mut().push(position.to_owned());
            if self.fail_now {
                return Err(ReleaseError::Runtime(tauri::Error::FailedToReceiveMessage));
            }
            let answer = self.answers.borrow_mut().pop_front();
            let accepted = match answer {
                Some((accepted, read)) => {
                    *self.answered.borrow_mut() = Some(read);
                    accepted
                }
                None => self.native_accepted.unwrap_or(true),
            };
            native_policy_result(policy, position, accepted, self.read_back())
        }
        fn read_back(&self) -> Result<ReadBack, String> {
            if let Some(read) = *self.answered.borrow() {
                return Ok(read);
            }
            self.read.clone().unwrap_or(Ok(REGULAR_WITH_MENU))
        }
    }

    /// The later tries' two edges with no thread and no clock: each wait is
    /// counted and returns at once, each try runs at once on this thread
    /// through [`later_try`], and with `gone_after` the main loop is gone
    /// once that many tries have run. `end` keeps each error it is handed.
    struct Turns<'a> {
        app: &'a Held,
        identifier: &'a str,
        gone_after: Option<u32>,
        waits: Cell<u32>,
        tries: Cell<u32>,
        last: Cell<Option<bool>>,
        ended: RefCell<Vec<ReleaseError>>,
    }

    impl<'a> Turns<'a> {
        fn new(app: &'a Held, identifier: &'a str, gone_after: Option<u32>) -> Self {
            Self {
                app,
                identifier,
                gone_after,
                waits: Cell::new(0),
                tries: Cell::new(0),
                last: Cell::new(None),
                ended: RefCell::new(Vec::new()),
            }
        }
    }

    impl LaterTurns for Turns<'_> {
        fn wait(&self) {
            self.waits.set(self.waits.get() + 1);
        }

        fn try_on_main(&self, attempt: u32) -> Option<bool> {
            assert!(attempt < RELEASE_TRIES, "asked for a try past the bound");
            if self.gone_after.is_some_and(|n| self.tries.get() >= n) {
                return None;
            }
            self.tries.set(self.tries.get() + 1);
            let more = later_try(self.app, self.identifier, attempt, |e| {
                self.ended.borrow_mut().push(e);
            });
            self.last.set(Some(more));
            Some(more)
        }
    }

    /// A release as the app runs it: setup's try through
    /// [`settle_in_setup`], then [`retry_on_later_turns`] on `turns`, at
    /// once on this thread. Returns setup's result: whether the build was
    /// held at all.
    fn run(turns: &Turns<'_>) -> Result<bool, ReleaseError> {
        let step = try_release(turns.app, turns.identifier, 0);
        let held = !matches!(step, Step::Released(false));
        settle_in_setup(step, turns.identifier, || {
            retry_on_later_turns(turns);
            Ok(())
        })
        .map(|()| held)
    }

    /// The outcome of a whole release and its number of tries, setup's
    /// included. A later failure is what `end` was handed, once.
    fn release(app: &Held, identifier: &str) -> (Result<bool, ReleaseError>, u32) {
        let turns = Turns::new(app, identifier, None);
        let held = match run(&turns) {
            Ok(held) => held,
            Err(e) => return (Err(e), 1),
        };
        let later = turns.tries.get();
        assert_eq!(turns.waits.get(), later, "one wait before each later try");
        let mut ended = turns.ended.take();
        assert!(ended.len() <= 1, "end called {} times", ended.len());
        let outcome = match (ended.pop(), turns.last.get()) {
            (Some(e), _) => Err(e),
            (None, None) => Ok(held),
            (None, Some(false)) => Ok(true),
            (None, Some(true)) => panic!("the later tries stopped with one still asked for"),
        };
        (outcome, 1 + later)
    }

    fn released(app: &Held, identifier: &str) -> Result<bool, ReleaseError> {
        release(app, identifier).0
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
            assert_eq!(released(&app, unseen).ok(), Some(true), "{unseen}");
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
            assert_eq!(released(&app, shown).ok(), Some(driven), "{shown}");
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
            released(&app, LANE),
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
        released(&app, LANE).expect("the requested policy is in effect");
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
        assert!(released(&app, LANE).is_err());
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
        let error = released(&app, LANE).expect_err("never regular");
        assert!(matches!(error, ReleaseError::NotRegular(_)), "{error:?}");
        assert!(
            error
                .to_string()
                .ends_with(&format!("after {RELEASE_TRIES} tries")),
            "{error}"
        );
    }

    /// AppKit refuses the switch `refused` times, then makes the app regular.
    /// Each refusal is followed by one later try, logged at its own position,
    /// until the bound is spent.
    #[test]
    fn a_refused_release_is_tried_again_up_to_the_bound() {
        let n = RELEASE_TRIES;
        for (name, refused, accepted_while_refused, want_tries, want_released) in [
            ("released in setup", 0, false, 1, true),
            ("refused once", 1, false, 2, true),
            ("refused all but the last", n - 1, false, n, true),
            ("refused every time", n, false, n, false),
            ("BOOL yes but read back held", 3, true, 4, true),
        ] {
            let app = Held::default();
            for _ in 0..refused {
                app.answers
                    .borrow_mut()
                    .push_back((accepted_while_refused, HELD_WITH_MENU));
            }
            app.answers
                .borrow_mut()
                .push_back((true, REGULAR_WITH_MENU));
            let (outcome, tries) = release(&app, LANE);
            assert_eq!(tries, want_tries, "{name}");
            let positions = app.positions.into_inner();
            let mut want = vec!["release-in-setup".to_owned()];
            want.extend((1..want_tries).map(|k| format!("release-retry attempt={k}")));
            assert_eq!(positions, want, "{name}");
            if want_released {
                assert_eq!(outcome.ok(), Some(true), "{name}");
            } else {
                let error = outcome.expect_err(name);
                assert!(matches!(error, ReleaseError::NotRegular(_)), "{name}");
                let text = error.to_string();
                assert!(
                    text.starts_with(&format!(
                        "focus: release-retry attempt={}: requested Regular (0), read back 2",
                        n - 1
                    )) && text.ends_with(&format!("; still not a regular app after {n} tries")),
                    "{name}: {text}"
                );
            }
        }
    }

    /// A released build AppKit reads back held or as an accessory until the
    /// bound is spent, with no main menu or an empty one, or not at all, fails.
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
            let readable = read.is_ok();
            let app = Held {
                read: Some(read),
                ..Held::default()
            };
            let (error, tries) = release(&app, LANE);
            let error = error.expect_err(name);
            if readable {
                assert!(matches!(error, ReleaseError::NotRegular(_)), "{name}");
            } else {
                assert!(matches!(error, ReleaseError::Native(_)), "{name}");
            }
            // Only a policy other than regular is worth another try.
            let want = if name == "held" || name == "accessory" {
                RELEASE_TRIES
            } else {
                1
            };
            assert_eq!(tries, want, "{name}");
        }
    }

    /// A try that fails while AppKit reads back a held policy is tried again
    /// only when AppKit answered: a runtime that could not be told fails at
    /// once.
    #[test]
    fn only_a_refusal_appkit_answered_is_tried_again() {
        let app = Held {
            fail_now: true,
            read: Some(Ok(HELD_WITH_MENU)),
            ..Held::default()
        };
        let (outcome, tries) = release(&app, LANE);
        assert!(
            matches!(outcome, Err(ReleaseError::Runtime(_))),
            "{outcome:?}"
        );
        assert_eq!(tries, 1);
    }

    /// The later tries end quietly once the main loop is gone, and a later
    /// try that fails in a way no turn mends ends the app once.
    #[test]
    fn the_later_tries_end_with_the_main_loop_or_a_lasting_failure() {
        let gone = Held {
            read: Some(Ok(HELD_WITH_MENU)),
            native_accepted: Some(true),
            ..Held::default()
        };
        let turns = Turns::new(&gone, LANE, Some(2));
        run(&turns).expect("setup goes on while the later tries run");
        assert_eq!(turns.tries.get(), 2, "the main loop is gone");
        assert_eq!(turns.waits.get(), 3, "a wait before each post");
        assert!(
            turns.ended.borrow().is_empty(),
            "a gone main loop ends nothing"
        );
        assert_eq!(gone.positions.borrow().len(), 3);

        let lasting = Held::default();
        lasting.answers.borrow_mut().extend([
            (false, HELD_WITH_MENU),
            (
                true,
                ReadBack {
                    policy: 0,
                    menu_items: None,
                },
            ),
        ]);
        let (outcome, tries) = release(&lasting, LANE);
        assert!(
            matches!(outcome, Err(ReleaseError::NotRegular(_))),
            "{outcome:?}"
        );
        assert_eq!(tries, 2);
    }

    /// Setup's try settles setup: done, failed, or the later tries started.
    /// A held app whose later tries cannot start fails setup.
    #[test]
    fn setup_fails_when_the_later_tries_cannot_start() {
        for (name, step, start, want_started, want) in [
            ("released", Step::Released(true), Ok(()), false, Ok(())),
            (
                "failed",
                Step::Failed(ReleaseError::NotRegular("lasting".to_owned())),
                Ok(()),
                false,
                Err("lasting".to_owned()),
            ),
            ("retry", Step::Retry, Ok(()), true, Ok(())),
            (
                "no thread",
                Step::Retry,
                Err(std::io::Error::other("no threads left")),
                true,
                Err(format!(
                    "focus: {LANE}: no thread to release the held app: no threads left"
                )),
            ),
        ] {
            let started = Cell::new(false);
            let got = settle_in_setup(step, LANE, || {
                started.set(true);
                start
            });
            assert_eq!(started.get(), want_started, "{name}");
            assert_eq!(got.map_err(|e| e.to_string()), want, "{name}");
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
    /// rule, so the permissions for the direct calls are never granted. The
    /// front end's own test, `app/src/lib/windowForward.test.ts`, catches a
    /// direct call in the page's source.
    #[test]
    fn no_capability_lets_the_page_pull_a_window_forward() {
        let caps =
            Path::new(hylla_config::source_root::test_package_dir_str()).join("capabilities");
        let hits = callers(
            &caps,
            &["json"],
            &[
                "allow-set-focus",
                "allow-request-user-attention",
                "allow-set-always-on-top",
            ],
            &[],
        );
        assert!(
            hits.is_empty(),
            "a capability lets the page pull a window forward directly:\n{}",
            hits.join("\n")
        );
    }
}
