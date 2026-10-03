//! Real AppKit input for the real-app tests, built only with the `wdio`
//! feature. WebDriver's own key and pointer actions are page events, and a page
//! event never reaches what the OS reaches: WebKit's key-equivalent handling,
//! the menu's key equivalents, WebKit's own context menu, a native file drop. A
//! test that must see what a person's Cmd+V, two-finger click or drop does
//! sends it here.
//!
//! The app runs behind the developer's work and never takes his keyboard, so it
//! is never the active app. AppKit gives an inactive app no key window and
//! drops a key event queued to it, so this hands each event to the window the
//! way `NSApplication` does for an active app: a key chord to the window's key
//! equivalents, then to the main menu's, then to the window itself; a mouse
//! event to the window. What happens after the window, in WebKit and the page,
//! is untouched.
//!
//! The page asks by emitting `wdio-native-input`; the answer is written to the
//! file the request names.

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Sel};
use objc2::{
    define_class, msg_send, sel, DefinedClass, Encode, Encoding, MainThreadMarker, MainThreadOnly,
};
use objc2_foundation::{NSArray, NSObject, NSString};
use serde::Deserialize;
use tauri::{AppHandle, Listener, Manager};

pub const EVENT: &str = "wdio-native-input";

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Point {
    x: f64,
    y: f64,
}
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Size {
    width: f64,
    height: f64,
}
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Rect {
    origin: Point,
    size: Size,
}
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

/// AppKit's values, from `NSEvent.h`.
const KEY_DOWN: usize = 10;
const KEY_UP: usize = 11;
const RIGHT_MOUSE_DOWN: usize = 3;
const RIGHT_MOUSE_UP: usize = 4;
const COMMAND: usize = 1 << 20;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Input {
    /// A Cmd chord: `chars` is what the key types, `key_code` its virtual key.
    CommandKey { chars: String, key_code: u16 },
    /// The main-menu item whose key equivalent is Cmd+`chars`, chosen as
    /// AppKit chooses it for an active app: its action sent to the window's
    /// first responder. The menu's own dispatch sends a nil-targeted action to
    /// the key window, and an inactive app has none, so that step is taken
    /// here, to the responder the key window would have had.
    MenuItem { chars: String },
    /// A secondary click at a point given in the page's CSS pixels.
    RightClick {
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
    /// A secondary click whose NATIVE menu is answered the moment AppKit
    /// starts tracking it: the item titled `choose` is performed and the menu
    /// closed at once, so it never waits over the developer's work. Its
    /// titles and the outcome go to `menu_report`; no menu writes nothing.
    ContextMenu {
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
        choose: String,
        menu_report: std::path::PathBuf,
    },
    /// Files dropped at a point given in the page's CSS pixels. The web view
    /// is handed the drag as AppKit hands it a person's: entered, updated,
    /// then performed, with the paths on a private pasteboard in the type
    /// Finder writes. Only AppKit's drag session is replaced; what the web
    /// view and the page do with the drop is untouched.
    DropFiles {
        paths: Vec<String>,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
    /// Plain text dropped at a point given in the page's CSS pixels: a drag
    /// that carries no file path, handed over as `DropFiles` hands its paths.
    DropText {
        text: String,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
}

struct DragIvars {
    pasteboard: Retained<AnyObject>,
    location: Point,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and this class does not
    // implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = DragIvars]
    struct DragInfo;

    /// The two `NSDraggingInfo` answers a web view's drop reads.
    impl DragInfo {
        #[unsafe(method(draggingPasteboard))]
        fn dragging_pasteboard(&self) -> *mut AnyObject {
            Retained::as_ptr(&self.ivars().pasteboard) as *mut AnyObject
        }

        #[unsafe(method(draggingLocation))]
        fn dragging_location(&self) -> Point {
            self.ivars().location
        }

        #[unsafe(method(draggingSourceOperationMask))]
        fn dragging_source_operation_mask(&self) -> usize {
            // NSDragOperationCopy.
            1
        }
    }
);

/// The first view under `view`, itself included, that is a `kind`.
///
/// WHY a kind and never a class name: wry names its class after its own
/// version, and key-value observing swaps in a subclass at run time.
///
/// # Safety
/// Main thread only; `view` is a live NSView or null.
unsafe fn find_view(view: *mut AnyObject, kind: &AnyClass) -> *mut AnyObject {
    if view.is_null() {
        return view;
    }
    let is: Bool = msg_send![view, isKindOfClass: kind];
    if is.as_bool() {
        return view;
    }
    let subviews: *mut AnyObject = msg_send![view, subviews];
    let count: usize = msg_send![subviews, count];
    for i in 0..count {
        let sub: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
        let found = find_view(sub, kind);
        if !found.is_null() {
            return found;
        }
    }
    std::ptr::null_mut()
}

/// What a drag carries on its pasteboard.
enum Payload<'a> {
    /// File paths, in the type Finder writes.
    Paths(&'a [String]),
    /// Plain text, with no file path.
    Text(&'a str),
}

/// The class of every view under `view`, indented by depth, so a missing view
/// can be told from one under another name.
///
/// # Safety
/// Main thread only; `view` is a live NSView or null.
unsafe fn view_classes(view: *mut AnyObject, depth: usize, out: &mut Vec<String>) {
    if view.is_null() {
        return;
    }
    out.push(format!(
        "{}{}",
        "  ".repeat(depth),
        (*view).class().name().to_string_lossy()
    ));
    let subviews: *mut AnyObject = msg_send![view, subviews];
    let count: usize = msg_send![subviews, count];
    for i in 0..count {
        let sub: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
        view_classes(sub, depth + 1, out);
    }
}

/// Drops `payload` on the window's web view at (`x`, `y`) in CSS pixels.
///
/// # Safety
/// Main thread only; `window` is a live NSWindow.
unsafe fn drop_on_webview(
    mtm: MainThreadMarker,
    window: *mut AnyObject,
    payload: Payload<'_>,
    x: f64,
    y: f64,
    device_pixel_ratio: f64,
) -> serde_json::Value {
    let content: *mut AnyObject = msg_send![window, contentView];
    let webview = find_view(content, class(c"WKWebView"));
    if webview.is_null() {
        let mut seen = Vec::new();
        view_classes(content, 0, &mut seen);
        return serde_json::json!({ "error": "no WKWebView in the window", "views": seen });
    }
    let scale: f64 = msg_send![window, backingScaleFactor];
    let frame: Rect = msg_send![webview, frame];
    let points = device_pixel_ratio / scale;
    let location = Point {
        x: x * points,
        y: frame.size.height - y * points,
    };
    // A uniquely named pasteboard, never the general one the developer uses.
    let pasteboard: Retained<AnyObject> =
        msg_send![class(c"NSPasteboard"), pasteboardWithUniqueName];
    let kind = NSString::from_str(match payload {
        Payload::Paths(_) => "NSFilenamesPboardType",
        Payload::Text(_) => "public.utf8-plain-text",
    });
    let kinds = NSArray::from_slice(&[&*kind]);
    let _: isize =
        msg_send![&*pasteboard, declareTypes: &*kinds, owner: std::ptr::null_mut::<AnyObject>()];
    let written: Bool = match payload {
        Payload::Paths(paths) => {
            let names: Vec<Retained<NSString>> =
                paths.iter().map(|p| NSString::from_str(p)).collect();
            let names = NSArray::from_retained_slice(&names);
            msg_send![&*pasteboard, setPropertyList: &*names, forType: &*kind]
        }
        Payload::Text(text) => {
            let text = NSString::from_str(text);
            msg_send![&*pasteboard, setString: &*text, forType: &*kind]
        }
    };
    if !written.as_bool() {
        let _: () = msg_send![&*pasteboard, releaseGlobally];
        return serde_json::json!({ "error": "the drag pasteboard refused the payload" });
    }
    let info = DragInfo::alloc(mtm).set_ivars(DragIvars {
        pasteboard: pasteboard.clone(),
        location,
    });
    let info: Retained<DragInfo> = msg_send![super(info), init];
    let entered: usize = msg_send![webview, draggingEntered: &*info];
    let updated: usize = msg_send![webview, draggingUpdated: &*info];
    let performed: Bool = msg_send![webview, performDragOperation: &*info];
    let _: () = msg_send![&*pasteboard, releaseGlobally];
    serde_json::json!({
        "entered": entered,
        "updated": updated,
        "performed": performed.as_bool(),
    })
}

struct MenuWatchIvars {
    choose: String,
    report: std::path::PathBuf,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and this class does not
    // implement Drop.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = MenuWatchIvars]
    struct MenuWatch;

    impl MenuWatch {
        /// `NSMenuDidBeginTrackingNotification`, posted on the main thread
        /// inside the menu's own tracking.
        #[unsafe(method(menuBegan:))]
        fn menu_began(&self, note: *mut AnyObject) {
            // SAFETY: main thread, inside AppKit's notification delivery; the
            // notification's object is the NSMenu that began tracking.
            let answer = unsafe { answer_menu(note, &self.ivars().choose) };
            if let Err(e) = std::fs::write(&self.ivars().report, answer.to_string()) {
                log::error!("wdio native input: menu report not written: {e}");
            }
            // SAFETY: removing an observer this class registered.
            unsafe {
                let center: *mut AnyObject =
                    msg_send![class(c"NSNotificationCenter"), defaultCenter];
                let _: () = msg_send![center, removeObserver: self];
            }
            MENU_WATCH.with(|w| w.borrow_mut().take());
        }
    }
);

thread_local! {
    /// The notification center holds its observers weakly; this keeps the one
    /// waiting alive until its menu shows.
    static MENU_WATCH: std::cell::RefCell<Option<Retained<MenuWatch>>> =
        const { std::cell::RefCell::new(None) };
}

/// The menu's titles; performs the enabled item titled `choose`, then closes
/// the menu with no animation, now and again once its tracking loop runs.
///
/// # Safety
/// Main thread only; `note` is a live NSNotification whose object is an NSMenu.
unsafe fn answer_menu(note: *mut AnyObject, choose: &str) -> serde_json::Value {
    let menu: *mut AnyObject = msg_send![note, object];
    if menu.is_null() {
        return serde_json::json!({ "error": "the notification carried no menu" });
    }
    let count: isize = msg_send![menu, numberOfItems];
    let mut titles = Vec::new();
    let mut chosen = None;
    for i in 0..count {
        let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
        let title: *mut NSString = msg_send![item, title];
        let title = if title.is_null() {
            String::new()
        } else {
            (*title).to_string()
        };
        let enabled: Bool = msg_send![item, isEnabled];
        if chosen.is_none() && title == choose && enabled.as_bool() {
            chosen = Some(i);
        }
        titles.push(title);
    }
    if let Some(i) = chosen {
        let _: () = msg_send![menu, performActionForItemAtIndex: i];
    }
    let _: () = msg_send![menu, cancelTrackingWithoutAnimation];
    let modes = NSArray::from_slice(&[&*NSString::from_str("kCFRunLoopCommonModes")]);
    let _: () = msg_send![
        menu,
        performSelector: sel!(cancelTrackingWithoutAnimation),
        withObject: std::ptr::null_mut::<AnyObject>(),
        afterDelay: 0.0f64,
        inModes: &*modes
    ];
    serde_json::json!({ "titles": titles, "performed": chosen.map(|_| choose) })
}

#[derive(Deserialize)]
struct Request {
    input: Input,
    /// Where the answer is written.
    report: std::path::PathBuf,
}

/// Listens for the page's requests for the life of the app.
pub fn install(app: &AppHandle) {
    let handle = app.clone();
    app.listen_any(EVENT, move |event| {
        let request: Request = match serde_json::from_str(event.payload()) {
            Ok(r) => r,
            Err(e) => {
                log::error!("wdio native input: unreadable request: {e}");
                return;
            }
        };
        let inner = handle.clone();
        if let Err(e) = handle.run_on_main_thread(move || {
            let answer = deliver(&inner, &request.input);
            if let Err(e) = std::fs::write(&request.report, answer.to_string()) {
                log::error!("wdio native input: report not written: {e}");
            }
        }) {
            log::error!("wdio native input: main thread unreachable: {e}");
        }
    });
}

fn class(name: &std::ffi::CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("AppKit class {name:?} missing"))
}

/// A Cmd chord's key event addressed to window `number`.
///
/// # Safety
/// Main thread only, as every AppKit call here.
unsafe fn command_key(
    kind: usize,
    chars: &str,
    key_code: u16,
    uptime: f64,
    number: isize,
) -> *mut AnyObject {
    let text = NSString::from_str(chars);
    msg_send![
        class(c"NSEvent"),
        keyEventWithType: kind,
        location: Point { x: 0.0, y: 0.0 },
        modifierFlags: COMMAND,
        timestamp: uptime,
        windowNumber: number,
        context: std::ptr::null_mut::<AnyObject>(),
        characters: &*text,
        charactersIgnoringModifiers: &*text,
        isARepeat: Bool::NO,
        keyCode: key_code
    ]
}

/// The item in `menu`, or any menu under it, whose key equivalent is
/// Cmd+`chars` alone: its title, its action and the item itself.
///
/// # Safety
/// Main thread only; `menu` is a live `NSMenu` or null.
unsafe fn menu_item(menu: *mut AnyObject, chars: &str) -> Option<(String, Sel, *mut AnyObject)> {
    if menu.is_null() {
        return None;
    }
    let count: isize = msg_send![menu, numberOfItems];
    for i in 0..count {
        let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
        let key: *mut NSString = msg_send![item, keyEquivalent];
        let mask: usize = msg_send![item, keyEquivalentModifierMask];
        let action: Option<Sel> = msg_send![item, action];
        if let Some(action) = action {
            if !key.is_null() && (*key).to_string() == chars && mask == COMMAND {
                let title: *mut NSString = msg_send![item, title];
                let title = if title.is_null() {
                    String::new()
                } else {
                    (*title).to_string()
                };
                return Some((title, action, item));
            }
        }
        let sub: *mut AnyObject = msg_send![item, submenu];
        if let Some(found) = menu_item(sub, chars) {
            return Some(found);
        }
    }
    None
}

/// A secondary click at (`x`, `y`) in the page's CSS pixels, handed to `window`.
///
/// # Safety
/// Main thread only; `window` is a live NSWindow.
unsafe fn right_click(
    window: *mut AnyObject,
    x: f64,
    y: f64,
    device_pixel_ratio: f64,
    uptime: f64,
    number: isize,
) {
    let scale: f64 = msg_send![window, backingScaleFactor];
    let content: *mut AnyObject = msg_send![window, contentView];
    let frame: Rect = msg_send![content, frame];
    let points = device_pixel_ratio / scale;
    let at = Point {
        x: x * points,
        y: frame.size.height - y * points,
    };
    for kind in [RIGHT_MOUSE_DOWN, RIGHT_MOUSE_UP] {
        let ev: *mut AnyObject = msg_send![
            class(c"NSEvent"),
            mouseEventWithType: kind,
            location: at,
            modifierFlags: 0usize,
            timestamp: uptime,
            windowNumber: number,
            context: std::ptr::null_mut::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: 1.0f32
        ];
        let _: () = msg_send![window, sendEvent: ev];
    }
}

fn deliver(app: &AppHandle, input: &Input) -> serde_json::Value {
    let Some(main) = app.get_webview_window("main") else {
        return serde_json::json!({ "error": "no main window" });
    };
    let window = match main.ns_window() {
        Ok(w) => w as *mut AnyObject,
        Err(e) => return serde_json::json!({ "error": e.to_string() }),
    };
    // SAFETY: on the main thread (`run_on_main_thread`), with a live NSWindow
    // Tauri owns and AppKit classes that exist on every supported macOS.
    unsafe {
        let ns_app: *mut AnyObject = msg_send![class(c"NSApplication"), sharedApplication];
        let number: isize = msg_send![window, windowNumber];
        let uptime: f64 = {
            let info: *mut AnyObject = msg_send![class(c"NSProcessInfo"), processInfo];
            msg_send![info, systemUptime]
        };
        let active: Bool = msg_send![ns_app, isActive];
        let mut taken_by = Vec::new();
        match input {
            Input::MenuItem { chars } => {
                let menu: *mut AnyObject = msg_send![ns_app, mainMenu];
                let Some((title, action, item)) = menu_item(menu, chars) else {
                    return serde_json::json!({ "error": format!("no menu item for Cmd+{chars}") });
                };
                let responder: *mut AnyObject = msg_send![window, firstResponder];
                let sent: Bool = msg_send![ns_app, sendAction: action, to: responder, from: item];
                let class_name = if responder.is_null() {
                    "none".to_owned()
                } else {
                    (*responder).class().name().to_string_lossy().into_owned()
                };
                return serde_json::json!({
                    "app_active": active.as_bool(),
                    "item": title,
                    "action": action.name().to_string_lossy(),
                    "responder": class_name,
                    "sent": sent.as_bool(),
                });
            }
            Input::CommandKey { chars, key_code } => {
                let event = |kind: usize| command_key(kind, chars, *key_code, uptime, number);
                let down = event(KEY_DOWN);
                let by_window: Bool = msg_send![window, performKeyEquivalent: down];
                if by_window.as_bool() {
                    taken_by.push("window key equivalent");
                } else {
                    let menu: *mut AnyObject = msg_send![ns_app, mainMenu];
                    let by_menu: Bool = if menu.is_null() {
                        Bool::NO
                    } else {
                        msg_send![menu, performKeyEquivalent: down]
                    };
                    if by_menu.as_bool() {
                        taken_by.push("main menu key equivalent");
                    } else {
                        let _: () = msg_send![window, sendEvent: down];
                        taken_by.push("window keyDown");
                    }
                }
                let _: () = msg_send![window, sendEvent: event(KEY_UP)];
            }
            Input::RightClick {
                x,
                y,
                device_pixel_ratio,
            } => {
                right_click(window, *x, *y, *device_pixel_ratio, uptime, number);
                taken_by.push("window mouse");
            }
            Input::ContextMenu {
                x,
                y,
                device_pixel_ratio,
                choose,
                menu_report,
            } => {
                let Some(mtm) = MainThreadMarker::new() else {
                    return serde_json::json!({ "error": "not on the main thread" });
                };
                let watch = MenuWatch::alloc(mtm).set_ivars(MenuWatchIvars {
                    choose: choose.clone(),
                    report: menu_report.clone(),
                });
                let watch: Retained<MenuWatch> = msg_send![super(watch), init];
                let center: *mut AnyObject =
                    msg_send![class(c"NSNotificationCenter"), defaultCenter];
                let name = NSString::from_str("NSMenuDidBeginTrackingNotification");
                let _: () = msg_send![
                    center,
                    addObserver: &*watch,
                    selector: sel!(menuBegan:),
                    name: &*name,
                    object: std::ptr::null_mut::<AnyObject>()
                ];
                MENU_WATCH.with(|w| *w.borrow_mut() = Some(watch));
                right_click(window, *x, *y, *device_pixel_ratio, uptime, number);
                taken_by.push("window mouse");
            }
            Input::DropFiles {
                paths,
                x,
                y,
                device_pixel_ratio,
            } => {
                let Some(mtm) = MainThreadMarker::new() else {
                    return serde_json::json!({ "error": "not on the main thread" });
                };
                return drop_on_webview(
                    mtm,
                    window,
                    Payload::Paths(paths),
                    *x,
                    *y,
                    *device_pixel_ratio,
                );
            }
            Input::DropText {
                text,
                x,
                y,
                device_pixel_ratio,
            } => {
                let Some(mtm) = MainThreadMarker::new() else {
                    return serde_json::json!({ "error": "not on the main thread" });
                };
                return drop_on_webview(
                    mtm,
                    window,
                    Payload::Text(text),
                    *x,
                    *y,
                    *device_pixel_ratio,
                );
            }
        }
        serde_json::json!({ "app_active": active.as_bool(), "taken_by": taken_by })
    }
}
