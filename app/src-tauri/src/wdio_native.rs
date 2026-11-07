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
//!
//! The clipboard is the person's, never a test's: this build copies and pastes
//! through a private pasteboard (`use_private_pasteboard`), and a test puts its
//! text, file or picture there.

use std::sync::{Mutex, OnceLock};

#[derive(Default)]
struct NoticeObservation {
    limit: usize,
    notices: std::collections::BTreeMap<String, (crate::bell::BellNotice, u64)>,
    error: Option<String>,
}

static NOTICE_OBSERVATION: Mutex<Option<NoticeObservation>> = Mutex::new(None);

/// Successful writes remain observable after the open card retires the notice.
pub(crate) fn notice_persisted(notice: &crate::bell::BellNotice) {
    let mut slot = NOTICE_OBSERVATION.lock().expect("notice observation lock");
    let Some(observation) = slot.as_mut() else {
        return;
    };
    observation.record(notice);
}

impl NoticeObservation {
    fn record(&mut self, notice: &crate::bell::BellNotice) {
        let identity = &notice.id;
        if let Some((_, count)) = self.notices.get_mut(identity) {
            match count.checked_add(1) {
                Some(next) => *count = next,
                None => self.error = Some("notice persistence count overflow".into()),
            }
        } else if self.notices.len() == self.limit {
            self.error = Some(format!(
                "notice observation exceeded {} identities",
                self.limit
            ));
        } else {
            self.notices.insert(identity.clone(), (notice.clone(), 1));
        }
    }
}

fn notice_observation(input: &Input) -> serde_json::Value {
    let mut slot = NOTICE_OBSERVATION.lock().expect("notice observation lock");
    match input {
        Input::ObserveNotices { limit } => {
            if slot.is_some() || *limit == 0 {
                return serde_json::json!({ "error": "notice observer already armed or empty limit" });
            }
            *slot = Some(NoticeObservation {
                limit: *limit,
                ..Default::default()
            });
            serde_json::json!({ "armed": true })
        }
        Input::ObservedNotices => match slot.as_ref() {
            Some(observation) => serde_json::json!({
                "notices": observation.notices.values().map(|(notice, count)|
                    serde_json::json!({ "notice": notice, "count": count })
                ).collect::<Vec<_>>(),
                "error": observation.error,
            }),
            None => serde_json::json!({ "error": "notice observer is not armed" }),
        },
        Input::StopObservingNotices => {
            *slot = None;
            serde_json::json!({ "stopped": true })
        }
        _ => unreachable!("notice observation route"),
    }
}

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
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
const LEFT_MOUSE_DOWN: usize = 1;
const LEFT_MOUSE_UP: usize = 2;
const RIGHT_MOUSE_DOWN: usize = 3;
const RIGHT_MOUSE_UP: usize = 4;
const LEFT_MOUSE_DRAGGED: usize = 6;
const COMMAND: usize = 1 << 20;
const SHIFT: usize = 1 << 17;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Input {
    /// A Cmd chord: `chars` is what the key types, `key_code` its virtual key.
    CommandKey {
        chars: String,
        key_code: u16,
    },
    /// One key with no modifier, pressed and let go in the webview window
    /// `window`: a trusted key, so the page's own default actions run, as
    /// Enter submitting the form its text box is in.
    Key {
        chars: String,
        key_code: u16,
        window: String,
    },
    /// The main-menu item whose key equivalent is Cmd+`chars`, Cmd+Shift+`chars`
    /// with `shift` (Redo's), chosen as AppKit chooses it for an active app:
    /// its action sent up the responder chain from the window's first
    /// responder. The menu's own dispatch sends a nil-targeted action to the
    /// key window, and an inactive app has none, so the walk starts here, at
    /// the responder the key window would have had.
    MenuItem {
        chars: String,
        #[serde(default)]
        shift: bool,
    },
    /// The main menu's Quit, chosen as a click on it chooses it: the menu
    /// holding it performs it, sending `terminate:` up the responder chain.
    QuitMenuItem,
    /// The quit Apple Event the Dock's Quit sends, addressed to this process
    /// by its pid and queued as one from the Dock is. With `reason`, the
    /// four-character code the system's own quit carries at a shutdown
    /// (`shut`), a restart (`rest`) or a logout (`logo`), as its `why?`
    /// attribute.
    QuitAppleEvent {
        #[serde(default)]
        reason: Option<String>,
    },
    /// The main window's close button pressed, as a click on it presses it.
    CloseWindow,
    /// The main window's minimise button pressed, as a click on it presses
    /// it: the window goes to the Dock.
    MinimizeWindow,
    /// The main window given another frame by something outside the app, as
    /// a window manager tiling a window that comes back from the Dock does.
    /// In AppKit's points, origin at the bottom left of the main screen.
    SetFrame {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// What AppKit says of the app's windows: whether the app is active, and
    /// for each webview window, front to back, its label and whether it is
    /// minimised, visible and key.
    WindowState,
    /// Current persisted notices, before a webview can retire its local copy.
    WorkNotices,
    ObserveNotices {
        limit: usize,
    },
    ObservedNotices,
    StopObservingNotices,
    /// One step of a primary-button drag at a point given in the page's CSS
    /// pixels: the button going down, the mouse moving with it held, or the
    /// button coming up. Each step is its own request, so the page handles one
    /// before the next arrives, as it does a person's.
    LeftMouse {
        phase: MousePhase,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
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
    /// then performed, with one file URL per item on a private pasteboard, as
    /// Finder writes them. Only AppKit's drag session is replaced; what the web
    /// view and the page do with the drop is untouched.
    DropFiles {
        paths: Vec<String>,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
    /// Files dragged to a point given in the page's CSS pixels and held there,
    /// not dropped: entered and updated as `DropFiles` is, so what the page
    /// shows while a drag is over it can be seen. `EndDrag` ends it.
    HoverFiles {
        paths: Vec<String>,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
    /// The drag `HoverFiles` left leaves the web view without a drop.
    EndDrag,
    /// Plain text dropped at a point given in the page's CSS pixels: a drag
    /// that carries no file path, handed over as `DropFiles` hands its paths.
    DropText {
        text: String,
        x: f64,
        y: f64,
        device_pixel_ratio: f64,
    },
    /// The private pasteboard (`use_private_pasteboard`) now holds `text`.
    PutText {
        text: String,
    },
    /// The private pasteboard now holds what Finder's Copy of the file at
    /// `path` holds: its file URL, its name as text, and its icon.
    PutFileCopy {
        path: String,
    },
    /// The private pasteboard now holds the PNG at `png` as a picture with no
    /// file: what a screenshot taken to the clipboard leaves.
    PutPicture {
        png: String,
    },
    /// The private pasteboard's text and types.
    ReadPasteboard,
}

/// Which part of a primary-button drag a [`Input::LeftMouse`] is.
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum MousePhase {
    Down,
    Drag,
    Up,
}

/// The pasteboard this build copies and pastes through, in place of the
/// system's general one.
struct PrivatePasteboard {
    board: Retained<AnyObject>,
    /// The system's general pasteboard, read only for its change count.
    system: Retained<AnyObject>,
    /// The name WebKit asks for when it means the system clipboard.
    general_name: Retained<NSString>,
    with_name: Imp,
}

// SAFETY: NSPasteboard is safe to use from any thread, and these objects live
// for the life of the process.
unsafe impl Send for PrivatePasteboard {}
// SAFETY: as for `Send`.
unsafe impl Sync for PrivatePasteboard {}

static PRIVATE: OnceLock<PrivatePasteboard> = OnceLock::new();

type WithName = unsafe extern "C-unwind" fn(*const AnyClass, Sel, *mut NSString) -> *mut AnyObject;

unsafe extern "C-unwind" fn private_general(_: *const AnyClass, _: Sel) -> *mut AnyObject {
    let private = PRIVATE.get().expect("installed before this IMP");
    Retained::as_ptr(&private.board) as *mut AnyObject
}

unsafe extern "C-unwind" fn private_with_name(
    cls: *const AnyClass,
    sel: Sel,
    name: *mut NSString,
) -> *mut AnyObject {
    let private = PRIVATE.get().expect("installed before this IMP");
    if !name.is_null() && (*name).isEqualToString(&private.general_name) {
        return Retained::as_ptr(&private.board) as *mut AnyObject;
    }
    // SAFETY: `with_name` is the IMP this replaced, whose signature this is.
    let original: WithName = std::mem::transmute::<Imp, WithName>(private.with_name);
    original(cls, sel, name)
}

/// Points both names AppKit and WebKit give the system clipboard at a private
/// pasteboard, for the life of this process: `+[NSPasteboard
/// generalPasteboard]`, which the clipboard plugin reads through, and
/// `+[NSPasteboard pasteboardWithName:]` with the general name, which WebKit's
/// copy and paste use. Run before any plugin starts: the clipboard plugin keeps
/// the pasteboard it is handed at start.
pub fn use_private_pasteboard() {
    let cls = class(c"NSPasteboard");
    // SAFETY: AppKit class methods that exist on every supported macOS; the
    // replacement IMPs have the signatures of the methods they replace and
    // never return null where the originals did not.
    unsafe {
        let system: Retained<AnyObject> = msg_send![cls, generalPasteboard];
        let general_name: Retained<NSString> = msg_send![&*system, name];
        let board: Retained<AnyObject> = msg_send![cls, pasteboardWithUniqueName];
        let general = cls
            .class_method(sel!(generalPasteboard))
            .expect("+[NSPasteboard generalPasteboard]");
        let with_name = cls
            .class_method(sel!(pasteboardWithName:))
            .expect("+[NSPasteboard pasteboardWithName:]");
        let installed = PRIVATE.set(PrivatePasteboard {
            board,
            system,
            general_name,
            with_name: with_name.implementation(),
        });
        if installed.is_err() {
            return;
        }
        with_name.set_implementation(std::mem::transmute::<WithName, Imp>(private_with_name));
        general.set_implementation(std::mem::transmute::<
            unsafe extern "C-unwind" fn(*const AnyClass, Sel) -> *mut AnyObject,
            Imp,
        >(private_general));
    }
}

/// Clears the private pasteboard and writes `items` (NSPasteboardWriting) to it.
///
/// # Safety
/// Main thread only; every item is a live NSPasteboardWriting object.
unsafe fn put_on_private(items: &[Retained<AnyObject>]) -> serde_json::Value {
    let Some(private) = PRIVATE.get() else {
        return serde_json::json!({ "error": "no private pasteboard: refusing to touch the system clipboard" });
    };
    let _: isize = msg_send![&*private.board, clearContents];
    let items = NSArray::from_retained_slice(items);
    let written: Bool = msg_send![&*private.board, writeObjects: &*items];
    if !written.as_bool() {
        return serde_json::json!({ "error": "the private pasteboard refused the write" });
    }
    pasteboard_state(private)
}

/// What the private pasteboard holds, whether both clipboard names lead to it,
/// and the system clipboard's change count, which a test compares before and
/// after to prove nothing was written there.
///
/// # Safety
/// Main thread only.
unsafe fn pasteboard_state(private: &PrivatePasteboard) -> serde_json::Value {
    let cls = class(c"NSPasteboard");
    let board = Retained::as_ptr(&private.board) as *mut AnyObject;
    let general: *mut AnyObject = msg_send![cls, generalPasteboard];
    let named: *mut AnyObject = msg_send![cls, pasteboardWithName: &*private.general_name];
    let text_type = NSString::from_str("public.utf8-plain-text");
    let text: *mut NSString = msg_send![board, stringForType: &*text_type];
    let types: *mut NSArray<NSString> = msg_send![board, types];
    let types: Vec<String> = if types.is_null() {
        Vec::new()
    } else {
        (*types).iter().map(|t| t.to_string()).collect()
    };
    let system_change_count: isize = msg_send![&*private.system, changeCount];
    // How macOS would answer a programmatic read of the system clipboard
    // (`NSPasteboardAccessBehavior`, macOS 15.4+), read without reading the
    // clipboard: whether the "Paste from Other Apps" alert applies here at all.
    let asks: Bool = msg_send![&*private.system, respondsToSelector: sel!(accessBehavior)];
    let system_access_behavior: Option<isize> = asks
        .as_bool()
        .then(|| msg_send![&*private.system, accessBehavior]);
    serde_json::json!({
        "private": general == board && named == board,
        "text": if text.is_null() { None } else { Some((*text).to_string()) },
        "types": types,
        "system_change_count": system_change_count,
        "system_access_behavior": system_access_behavior,
    })
}

/// Finder's Copy of `path`: its file URL, its name as text, and its icon.
///
/// # Safety
/// Main thread only.
unsafe fn file_copy_item(path: &str) -> Retained<AnyObject> {
    let item: Retained<AnyObject> = msg_send![class(c"NSPasteboardItem"), new];
    let path = NSString::from_str(path);
    let url: *mut AnyObject = msg_send![class(c"NSURL"), fileURLWithPath: &*path];
    let url_text: *mut NSString = msg_send![url, absoluteString];
    let name: *mut NSString = msg_send![&*path, lastPathComponent];
    let _: Bool =
        msg_send![&*item, setString: url_text, forType: &*NSString::from_str("public.file-url")];
    let _: Bool =
        msg_send![&*item, setString: name, forType: &*NSString::from_str("public.utf8-plain-text")];
    let workspace: *mut AnyObject = msg_send![class(c"NSWorkspace"), sharedWorkspace];
    let icon: *mut AnyObject = msg_send![workspace, iconForFile: &*path];
    let _: () = msg_send![icon, setSize: Size { width: 1024.0, height: 1024.0 }];
    let tiff: *mut AnyObject = msg_send![icon, TIFFRepresentation];
    let _: Bool = msg_send![&*item, setData: tiff, forType: &*NSString::from_str("public.tiff")];
    item
}

/// The PNG at `png` as a picture with no file, or None when it cannot be read.
///
/// # Safety
/// Main thread only.
unsafe fn picture_item(png: &str) -> Option<Retained<AnyObject>> {
    let data: *mut AnyObject =
        msg_send![class(c"NSData"), dataWithContentsOfFile: &*NSString::from_str(png)];
    if data.is_null() {
        return None;
    }
    let rep: *mut AnyObject = msg_send![class(c"NSBitmapImageRep"), imageRepWithData: data];
    if rep.is_null() {
        return None;
    }
    let tiff: *mut AnyObject = msg_send![rep, TIFFRepresentation];
    let item: Retained<AnyObject> = msg_send![class(c"NSPasteboardItem"), new];
    let _: Bool = msg_send![&*item, setData: tiff, forType: &*NSString::from_str("public.tiff")];
    let _: Bool = msg_send![&*item, setData: data, forType: &*NSString::from_str("public.png")];
    Some(item)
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
    /// File paths, one file URL per item, as Finder writes them.
    Paths(&'a [String]),
    /// Plain text, with no file path.
    Text(&'a str),
}

/// The drag item for the file at `path`: its file URL.
///
/// # Safety
/// Main thread only.
unsafe fn dragged_file(path: &str) -> Retained<AnyObject> {
    let item: Retained<AnyObject> = msg_send![class(c"NSPasteboardItem"), new];
    let path = NSString::from_str(path);
    let url: *mut AnyObject = msg_send![class(c"NSURL"), fileURLWithPath: &*path];
    let url_text: *mut NSString = msg_send![url, absoluteString];
    let _: Bool =
        msg_send![&*item, setString: url_text, forType: &*NSString::from_str("public.file-url")];
    item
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

/// Drags `payload` over the window's web view to (`x`, `y`) in CSS pixels,
/// then drops it there when `perform`, else leaves it hovering.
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
    perform: bool,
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
    let _: isize = msg_send![&*pasteboard, clearContents];
    let objects: Vec<Retained<AnyObject>> = match payload {
        Payload::Paths(paths) => paths.iter().map(|p| dragged_file(p)).collect(),
        Payload::Text(text) => {
            let item: Retained<AnyObject> = msg_send![class(c"NSPasteboardItem"), new];
            let _: Bool = msg_send![
                &*item,
                setString: &*NSString::from_str(text),
                forType: &*NSString::from_str("public.utf8-plain-text")
            ];
            vec![item]
        }
    };
    let objects = NSArray::from_retained_slice(&objects);
    let written: Bool = msg_send![&*pasteboard, writeObjects: &*objects];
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
    if !perform {
        let _: () = msg_send![&*pasteboard, releaseGlobally];
        return serde_json::json!({ "entered": entered, "updated": updated });
    }
    // AppKit asks before it performs; a refusal here ends a person's drop.
    let prepared: Bool = msg_send![webview, prepareForDragOperation: &*info];
    let performed: Bool = msg_send![webview, performDragOperation: &*info];
    let _: () = msg_send![&*pasteboard, releaseGlobally];
    serde_json::json!({
        "entered": entered,
        "updated": updated,
        "prepared": prepared.as_bool(),
        "performed": performed.as_bool(),
    })
}

/// The drag a [`Input::HoverFiles`] left over the web view leaves it, as a
/// person's does when they let go elsewhere or press Escape.
///
/// # Safety
/// Main thread only; `window` is a live NSWindow.
unsafe fn leave_webview(mtm: MainThreadMarker, window: *mut AnyObject) -> serde_json::Value {
    let content: *mut AnyObject = msg_send![window, contentView];
    let webview = find_view(content, class(c"WKWebView"));
    if webview.is_null() {
        return serde_json::json!({ "error": "no WKWebView in the window" });
    }
    let pasteboard: Retained<AnyObject> =
        msg_send![class(c"NSPasteboard"), pasteboardWithUniqueName];
    let info = DragInfo::alloc(mtm).set_ivars(DragIvars {
        pasteboard: pasteboard.clone(),
        location: Point { x: 0.0, y: 0.0 },
    });
    let info: Retained<DragInfo> = msg_send![super(info), init];
    let _: () = msg_send![webview, draggingExited: &*info];
    let _: () = msg_send![&*pasteboard, releaseGlobally];
    serde_json::json!({ "left": true })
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
        if matches!(
            &request.input,
            Input::ObserveNotices { .. } | Input::ObservedNotices | Input::StopObservingNotices
        ) {
            let answer = notice_observation(&request.input);
            if let Err(error) = std::fs::write(&request.report, answer.to_string()) {
                log::error!("wdio native input: observation report not written: {error}");
            }
            return;
        }
        if matches!(&request.input, Input::WorkNotices) {
            let inner = handle.clone();
            tauri::async_runtime::spawn(async move {
                let answer = match inner.try_state::<crate::hylla::HyllaState>() {
                    Some(state) => match crate::bell::list(state.work()).await {
                        Ok(notices) => serde_json::json!({ "notices": notices }),
                        Err(error) => serde_json::json!({ "error": error }),
                    },
                    None => serde_json::json!({ "error": "work graph is not managed" }),
                };
                if let Err(error) = std::fs::write(&request.report, answer.to_string()) {
                    log::error!("wdio native input: notice report not written: {error}");
                }
            });
            return;
        }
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

/// The private WKWebView setter [`keep_parked_page_visible`] calls.
const OCCLUSION_SETTER: &str = "_setWindowOcclusionDetectionEnabled:";

/// Keeps `webview`'s page visible to WebKit while its window is parked out of
/// sight. Called as each page starts loading, so every window the app opens,
/// Settings among them, gets it before its page runs.
///
/// WHY a private WebKit API, and only in this test build: a test app is parked
/// on a workspace the developer is not looking at, so AppKit reports its
/// window occluded. WebKit then marks the page hidden and freezes its
/// animations, and a spec sees a popover that has closed still drawn. No
/// public setting reaches this: wry maps Tauri's `backgroundThrottling` only
/// to `inactiveSchedulingPolicy`, which leaves occlusion detection on. A
/// WebKit without the setter stops the app, naming it, rather than let specs
/// run on a page that may be hidden.
pub fn keep_parked_page_visible(webview: &tauri::Webview) -> Result<(), String> {
    let label = webview.label().to_owned();
    webview
        .with_webview(|webview| {
            let view = webview.inner() as *mut AnyObject;
            // SAFETY: `with_webview` runs this on the main thread, with the
            // window's live WKWebView.
            unsafe {
                let known: Bool = msg_send![
                    view,
                    respondsToSelector: sel!(_setWindowOcclusionDetectionEnabled:)
                ];
                assert!(
                    known.as_bool(),
                    "wdio: this WebKit's WKWebView has no {OCCLUSION_SETTER}, so a parked test \
                     window's page goes hidden; the real-app specs cannot run on it"
                );
                let _: () = msg_send![view, _setWindowOcclusionDetectionEnabled: Bool::NO];
            }
        })
        .map_err(|e| format!("wdio: the {label} window's webview is unreachable: {e}"))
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
    key_event(kind, chars, key_code, COMMAND, uptime, number)
}

/// Puts one event of the app's own through its event loop, as a person's next
/// event goes. An event sent here never passes through that loop, and passing
/// through it is what ends the undo group each event's edits are kept in:
/// without it every edit since the app started stays in one group, and one
/// Undo takes all of them.
///
/// # Safety
/// Main thread only, with the shared `NSApplication`.
unsafe fn end_event_undo_group(ns_app: *mut AnyObject) {
    const APPLICATION_DEFINED: usize = 15;
    let event: *mut AnyObject = msg_send![
        class(c"NSEvent"),
        otherEventWithType: APPLICATION_DEFINED,
        location: Point { x: 0.0, y: 0.0 },
        modifierFlags: 0usize,
        timestamp: 0.0f64,
        windowNumber: 0isize,
        context: std::ptr::null_mut::<AnyObject>(),
        subtype: 0i16,
        data1: 0isize,
        data2: 0isize
    ];
    if !event.is_null() {
        let _: () = msg_send![ns_app, postEvent: event, atStart: Bool::NO];
    }
}

/// A key event with `modifiers` addressed to window `number`.
///
/// # Safety
/// Main thread only, as every AppKit call here.
unsafe fn key_event(
    kind: usize,
    chars: &str,
    key_code: u16,
    modifiers: usize,
    uptime: f64,
    number: isize,
) -> *mut AnyObject {
    let text = NSString::from_str(chars);
    msg_send![
        class(c"NSEvent"),
        keyEventWithType: kind,
        location: Point { x: 0.0, y: 0.0 },
        modifierFlags: modifiers,
        timestamp: uptime,
        windowNumber: number,
        context: std::ptr::null_mut::<AnyObject>(),
        characters: &*text,
        charactersIgnoringModifiers: &*text,
        isARepeat: Bool::NO,
        keyCode: key_code
    ]
}

/// Whether a menu item's key equivalent `key` with modifiers `mask` is
/// Cmd+`chars`, or Cmd+Shift+`chars` with `shift`. AppKit stores a Shift chord
/// either as the Shift flag or as the capital letter with Cmd alone.
fn chord_is(key: &str, mask: usize, chars: &str, shift: bool) -> bool {
    if shift {
        (key == chars && mask == COMMAND | SHIFT)
            || (key == chars.to_uppercase() && key != chars && mask == COMMAND)
    } else {
        key == chars && mask == COMMAND
    }
}

/// The item in `menu`, or any menu under it, whose key equivalent is
/// Cmd+`chars` alone, or Cmd+Shift+`chars` with `shift`: its title, its
/// action and the item itself.
///
/// # Safety
/// Main thread only; `menu` is a live `NSMenu` or null.
unsafe fn menu_item(
    menu: *mut AnyObject,
    chars: &str,
    shift: bool,
) -> Option<(String, Sel, *mut AnyObject)> {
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
            if !key.is_null() && chord_is(&(*key).to_string(), mask, chars, shift) {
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
        if let Some(found) = menu_item(sub, chars, shift) {
            return Some(found);
        }
    }
    None
}

/// The item in `menu`, or any menu under it, whose action is `action`: the
/// menu holding it, its index there, and its title.
///
/// # Safety
/// Main thread only; `menu` is a live `NSMenu` or null.
unsafe fn item_with_action(
    menu: *mut AnyObject,
    action: Sel,
) -> Option<(*mut AnyObject, isize, String)> {
    if menu.is_null() {
        return None;
    }
    let count: isize = msg_send![menu, numberOfItems];
    for i in 0..count {
        let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
        let its: Option<Sel> = msg_send![item, action];
        if its == Some(action) {
            let title: *mut NSString = msg_send![item, title];
            let title = if title.is_null() {
                String::new()
            } else {
                (*title).to_string()
            };
            return Some((menu, i, title));
        }
        let sub: *mut AnyObject = msg_send![item, submenu];
        if let Some(found) = item_with_action(sub, action) {
            return Some(found);
        }
    }
    None
}

extern "C" {
    static _dispatch_main_q: std::ffi::c_void;
    fn dispatch_async_f(
        queue: *const std::ffi::c_void,
        context: *mut std::ffi::c_void,
        work: extern "C" fn(*mut std::ffi::c_void),
    );
}

/// A menu and the index of the item to click in it.
struct Click(*mut AnyObject, isize);

extern "C" fn click(context: *mut std::ffi::c_void) {
    // SAFETY: `context` is the box `click_later` leaked, taken back once, on
    // the main queue, where the menu (held by the main menu) is still live.
    unsafe {
        let Click(menu, index) = *Box::from_raw(context.cast::<Click>());
        let _: () = msg_send![menu, performActionForItemAtIndex: index];
    }
}

/// Clicks item `index` of `menu` once the main queue next runs.
///
/// # Safety
/// `menu` is a live `NSMenu` the main menu holds.
unsafe fn click_later(menu: *mut AnyObject, index: isize) {
    let context = Box::into_raw(Box::new(Click(menu, index))).cast();
    dispatch_async_f(&raw const _dispatch_main_q, context, click);
}

/// AppKit's `kAENoReply`: the sender does not wait, as the Dock does not.
const AE_NO_REPLY: usize = 1;

/// Queues the core `quit` Apple Event to this process by its pid, carrying
/// `reason`, a four-character code, as its `why?` attribute when given.
///
/// # Safety
/// Main thread only.
unsafe fn send_quit_event(reason: Option<&str>) -> serde_json::Value {
    let descriptor = class(c"NSAppleEventDescriptor");
    let pid = libc::getpid();
    let reason = match reason.map(|r| <[u8; 4]>::try_from(r.as_bytes())) {
        None => None,
        Some(Ok(code)) => Some(u32::from_be_bytes(code)),
        Some(Err(_)) => {
            return serde_json::json!({ "error": format!("{reason:?} is not a four-character code") })
        }
    };
    let target: *mut AnyObject = msg_send![descriptor, descriptorWithProcessIdentifier: pid];
    if target.is_null() {
        return serde_json::json!({ "error": "no descriptor for this process" });
    }
    let event: *mut AnyObject = msg_send![
        descriptor,
        appleEventWithEventClass: u32::from_be_bytes(*b"aevt"),
        eventID: u32::from_be_bytes(*b"quit"),
        targetDescriptor: target,
        returnID: -1i16,
        transactionID: 0i32
    ];
    if event.is_null() {
        return serde_json::json!({ "error": "the quit event could not be made" });
    }
    if let Some(code) = reason {
        let why: *mut AnyObject = msg_send![descriptor, descriptorWithTypeCode: code];
        if why.is_null() {
            return serde_json::json!({ "error": "no descriptor for the quit's reason" });
        }
        let _: () = msg_send![
            event,
            setAttributeDescriptor: why,
            forKeyword: u32::from_be_bytes(*b"why?")
        ];
    }
    let mut error: *mut AnyObject = std::ptr::null_mut();
    let _reply: *mut AnyObject = msg_send![
        event,
        sendEventWithOptions: AE_NO_REPLY,
        timeout: 5.0f64,
        error: &mut error
    ];
    if !error.is_null() {
        let why: *mut NSString = msg_send![error, localizedDescription];
        let why = if why.is_null() {
            "no reason given".to_owned()
        } else {
            (*why).to_string()
        };
        return serde_json::json!({ "error": format!("the quit event was not sent: {why}") });
    }
    serde_json::json!({ "sent": "aevt/quit", "to_pid": pid, "reason": reason })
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
    for kind in [RIGHT_MOUSE_DOWN, RIGHT_MOUSE_UP] {
        let ev = mouse_event(window, kind, x, y, device_pixel_ratio, uptime, number);
        let _: () = msg_send![window, sendEvent: ev];
    }
}

/// One step of a primary-button drag, handed to the window's web view.
///
/// WHY the web view and not the window: AppKit gives a window that is not
/// key, which the app's always is since it never takes the front, a left
/// mouse-down only as the click that would activate it, and drops the drag
/// after it. The web view's own handlers are what the window calls for an
/// active app, so WebKit and the page see the person's events from there on.
///
/// # Safety
/// Main thread only; `window` is a live NSWindow.
unsafe fn left_mouse(
    window: *mut AnyObject,
    phase: MousePhase,
    x: f64,
    y: f64,
    device_pixel_ratio: f64,
    uptime: f64,
    number: isize,
) -> Result<(), serde_json::Value> {
    let content: *mut AnyObject = msg_send![window, contentView];
    let webview = find_view(content, class(c"WKWebView"));
    if webview.is_null() {
        let mut seen = Vec::new();
        view_classes(content, 0, &mut seen);
        return Err(serde_json::json!({ "error": "no WKWebView in the window", "views": seen }));
    }
    let kind = match phase {
        MousePhase::Down => LEFT_MOUSE_DOWN,
        MousePhase::Drag => LEFT_MOUSE_DRAGGED,
        MousePhase::Up => LEFT_MOUSE_UP,
    };
    let ev = mouse_event(window, kind, x, y, device_pixel_ratio, uptime, number);
    match phase {
        MousePhase::Down => {
            let _: () = msg_send![webview, mouseDown: ev];
        }
        MousePhase::Drag => {
            let _: () = msg_send![webview, mouseDragged: ev];
        }
        MousePhase::Up => {
            let _: () = msg_send![webview, mouseUp: ev];
        }
    }
    Ok(())
}

/// One mouse event of `kind` at (`x`, `y`) in the page's CSS pixels, in
/// `window`'s coordinates.
///
/// # Safety
/// Main thread only; `window` is a live NSWindow.
unsafe fn mouse_event(
    window: *mut AnyObject,
    kind: usize,
    x: f64,
    y: f64,
    device_pixel_ratio: f64,
    uptime: f64,
    number: isize,
) -> *mut AnyObject {
    let scale: f64 = msg_send![window, backingScaleFactor];
    let content: *mut AnyObject = msg_send![window, contentView];
    let frame: Rect = msg_send![content, frame];
    let points = device_pixel_ratio / scale;
    let at = Point {
        x: x * points,
        y: frame.size.height - y * points,
    };
    msg_send![
        class(c"NSEvent"),
        mouseEventWithType: kind,
        location: at,
        modifierFlags: 0usize,
        timestamp: uptime,
        windowNumber: number,
        context: std::ptr::null_mut::<AnyObject>(),
        eventNumber: 0isize,
        clickCount: 1isize,
        pressure: if kind == LEFT_MOUSE_UP { 0.0f32 } else { 1.0f32 }
    ]
}

/// AppKit's account of the app's webview windows, front to back as
/// `orderedWindows` lists them, which counts only windows on screen or in the
/// Dock; a window it does not list is reported after them with `ordered: false`.
///
/// # Safety
/// Main thread only; `ns_app` is the shared NSApplication.
unsafe fn window_state(app: &AppHandle, ns_app: *mut AnyObject, active: bool) -> serde_json::Value {
    let mut ours: Vec<(String, *mut AnyObject)> = Vec::new();
    for (label, w) in app.webview_windows() {
        if let Ok(ns) = w.ns_window() {
            ours.push((label, ns as *mut AnyObject));
        }
    }
    let describe = |label: &str, ns: *mut AnyObject, ordered: bool| {
        let mini: Bool = msg_send![ns, isMiniaturized];
        let visible: Bool = msg_send![ns, isVisible];
        let key: Bool = msg_send![ns, isKeyWindow];
        // The frame AppKit keeps, a minimised window's included: what a quit
        // must leave as it found it.
        let frame: Rect = msg_send![ns, frame];
        // Whether AppKit counts any of the window as on screen
        // (`NSWindowOcclusionStateVisible`, from `NSWindow.h`). WebKit's own
        // reading of it is off in this build, so the page cannot say.
        let occlusion: usize = msg_send![ns, occlusionState];
        serde_json::json!({
            "occluded": occlusion & (1 << 1) == 0,
            "label": label,
            "ordered": ordered,
            "miniaturized": mini.as_bool(),
            "visible": visible.as_bool(),
            "key": key.as_bool(),
            "frame": [frame.origin.x, frame.origin.y, frame.size.width, frame.size.height],
        })
    };
    let ordered: *mut AnyObject = msg_send![ns_app, orderedWindows];
    let count: usize = if ordered.is_null() {
        0
    } else {
        msg_send![ordered, count]
    };
    let mut windows = Vec::new();
    let mut seen = Vec::new();
    for i in 0..count {
        let ns: *mut AnyObject = msg_send![ordered, objectAtIndex: i];
        if let Some((label, _)) = ours.iter().find(|(_, w)| *w == ns) {
            windows.push(describe(label, ns, true));
            seen.push(ns);
        }
    }
    for (label, ns) in &ours {
        if !seen.contains(ns) {
            windows.push(describe(label, *ns, false));
        }
    }
    serde_json::json!({ "app_active": active, "windows": windows })
}

/// The undo manager the first responder's chain answers with, as it stands:
/// how deep its open grouping is, whether it can undo and redo, and the name
/// of what one Undo would take back. Reported beside every input, so a spec
/// whose Undo takes back more or less than one step says what AppKit held.
///
/// # Safety
/// Main thread only, with a live NSWindow.
unsafe fn undo_state(window: *mut AnyObject) -> serde_json::Value {
    let responder: *mut AnyObject = msg_send![window, firstResponder];
    let manager: *mut AnyObject = if responder.is_null() {
        msg_send![window, undoManager]
    } else {
        msg_send![responder, undoManager]
    };
    if manager.is_null() {
        return serde_json::json!({ "manager": null });
    }
    let level: isize = msg_send![manager, groupingLevel];
    let can_undo: Bool = msg_send![manager, canUndo];
    let can_redo: Bool = msg_send![manager, canRedo];
    let name: *mut NSString = msg_send![manager, undoActionName];
    let name = if name.is_null() {
        String::new()
    } else {
        (*name).to_string()
    };
    serde_json::json!({
        "grouping_level": level,
        "can_undo": can_undo.as_bool(),
        "can_redo": can_redo.as_bool(),
        "undo_action_name": name,
    })
}

fn deliver(app: &AppHandle, input: &Input) -> serde_json::Value {
    let label = match input {
        Input::Key { window, .. } => window.as_str(),
        _ => "main",
    };
    let Some(main) = app.get_webview_window(label) else {
        return serde_json::json!({ "error": format!("no window {label:?}") });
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
        let undo_before = undo_state(window);
        let mut taken_by = Vec::new();
        if matches!(
            input,
            Input::Key { .. }
                | Input::CommandKey { .. }
                | Input::LeftMouse { .. }
                | Input::RightClick { .. }
        ) {
            end_event_undo_group(ns_app);
        }
        match input {
            Input::MenuItem { chars, shift } => {
                let menu: *mut AnyObject = msg_send![ns_app, mainMenu];
                let Some((title, action, item)) = menu_item(menu, chars, *shift) else {
                    let chord = if *shift { "Cmd+Shift" } else { "Cmd" };
                    return serde_json::json!({ "error": format!("no menu item for {chord}+{chars}") });
                };
                let responder: *mut AnyObject = msg_send![window, firstResponder];
                // Up the responder chain from the first responder, as a
                // nil-targeted menu action goes: `undo:` is the window's, not
                // the webview's, and an action sent to a responder that lacks
                // it raises an Objective-C exception that aborts the app.
                let sent: Bool = if responder.is_null() {
                    Bool::NO
                } else {
                    msg_send![responder, tryToPerform: action, with: item]
                };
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
                    "undo_before": undo_before,
                    "undo_after": undo_state(window),
                });
            }
            Input::QuitMenuItem => {
                let menu: *mut AnyObject = msg_send![ns_app, mainMenu];
                let Some((holder, index, title)) = item_with_action(menu, sel!(terminate:)) else {
                    return serde_json::json!({ "error": "no menu item quits the app" });
                };
                // Clicked from the main queue, as AppKit's own menu tracking
                // runs it, and not inside this event callback: a quit that
                // goes through ends this process there, and the asker
                // watches the pid.
                click_later(holder, index);
                return serde_json::json!({ "app_active": active.as_bool(), "item": title });
            }
            Input::QuitAppleEvent { reason } => return send_quit_event(reason.as_deref()),
            Input::CloseWindow => {
                let _: () = msg_send![window, performClose: std::ptr::null_mut::<AnyObject>()];
                return serde_json::json!({ "app_active": active.as_bool(), "pressed": "close" });
            }
            Input::MinimizeWindow => {
                let _: () =
                    msg_send![window, performMiniaturize: std::ptr::null_mut::<AnyObject>()];
                let done: Bool = msg_send![window, isMiniaturized];
                return serde_json::json!({
                    "app_active": active.as_bool(),
                    "pressed": "minimize",
                    "miniaturized": done.as_bool(),
                });
            }
            Input::SetFrame { x, y, w, h } => {
                let to = Rect {
                    origin: Point { x: *x, y: *y },
                    size: Size {
                        width: *w,
                        height: *h,
                    },
                };
                let _: () = msg_send![window, setFrame: to, display: Bool::YES];
                let now: Rect = msg_send![window, frame];
                return serde_json::json!({
                    "frame": [now.origin.x, now.origin.y, now.size.width, now.size.height],
                });
            }
            Input::WorkNotices
            | Input::ObserveNotices { .. }
            | Input::ObservedNotices
            | Input::StopObservingNotices => {
                return serde_json::json!({ "error": "notice reads require the async fixture route" });
            }
            Input::WindowState => return window_state(app, ns_app, active.as_bool()),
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
            Input::Key {
                chars, key_code, ..
            } => {
                let event = |kind: usize| key_event(kind, chars, *key_code, 0, uptime, number);
                let _: () = msg_send![window, sendEvent: event(KEY_DOWN)];
                let _: () = msg_send![window, sendEvent: event(KEY_UP)];
                taken_by.push("window keyDown");
            }
            Input::LeftMouse {
                phase,
                x,
                y,
                device_pixel_ratio,
            } => {
                if let Err(refused) =
                    left_mouse(window, *phase, *x, *y, *device_pixel_ratio, uptime, number)
                {
                    return refused;
                }
                taken_by.push("web view mouse");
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
                    true,
                );
            }
            Input::HoverFiles {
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
                    false,
                );
            }
            Input::EndDrag => {
                let Some(mtm) = MainThreadMarker::new() else {
                    return serde_json::json!({ "error": "not on the main thread" });
                };
                return leave_webview(mtm, window);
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
                    true,
                );
            }
            Input::PutText { text } => {
                let item: Retained<AnyObject> = msg_send![class(c"NSPasteboardItem"), new];
                let text = NSString::from_str(text);
                let kind = NSString::from_str("public.utf8-plain-text");
                let _: Bool = msg_send![&*item, setString: &*text, forType: &*kind];
                return put_on_private(&[item]);
            }
            Input::PutFileCopy { path } => {
                return put_on_private(&[file_copy_item(path)]);
            }
            Input::PutPicture { png } => {
                let Some(item) = picture_item(png) else {
                    return serde_json::json!({ "error": format!("no picture at {png}") });
                };
                return put_on_private(&[item]);
            }
            Input::ReadPasteboard => {
                let Some(private) = PRIVATE.get() else {
                    return serde_json::json!({ "error": "no private pasteboard" });
                };
                return pasteboard_state(private);
            }
        }
        serde_json::json!({
            "app_active": active.as_bool(),
            "taken_by": taken_by,
            "undo_before": undo_before,
            "undo_after": undo_state(window),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{chord_is, NoticeObservation, COMMAND, SHIFT};

    fn observed_notice(id: &str, title: &str) -> crate::bell::BellNotice {
        crate::bell::BellNotice {
            id: id.into(),
            source: hylla_fe_api::BellSource::Terminal,
            agent: "builder".into(),
            kind: hylla_fe_api::BellKind::Comment,
            tab_id: 0,
            leaf_id: 0,
            session: None,
            shell_pid: None,
            title: Some(title.into()),
            question_id: Some("same-comment".into()),
            origin: Some("page".into()),
            at: "2026-01-01T00:00:00Z".into(),
            read: false,
        }
    }

    #[test]
    fn notices_for_one_comment_keep_their_own_identity_and_first_payload() {
        let mut observation = NoticeObservation {
            limit: 4,
            ..Default::default()
        };
        let automatic = observed_notice("automatic", "Card title");
        let mut explicit = observed_notice("explicit", "Recovery fixture notice");
        explicit.origin = None;
        observation.record(&automatic);
        observation.record(&explicit);
        assert_eq!(observation.notices.len(), 2);
        assert_eq!(observation.notices["automatic"], (automatic.clone(), 1));
        assert_eq!(observation.notices["explicit"], (explicit, 1));

        let mut rewritten = automatic.clone();
        rewritten.title = Some("Changed payload".into());
        observation.record(&rewritten);
        assert_eq!(observation.notices["automatic"], (automatic, 2));
        assert!(observation.error.is_none());
    }

    #[test]
    fn duplicate_automatic_notices_remain_two_observable_identities() {
        let mut observation = NoticeObservation {
            limit: 2,
            ..Default::default()
        };
        let first = observed_notice("automatic-1", "Card title");
        let mut second = first.clone();
        second.id = "automatic-2".into();
        observation.record(&first);
        observation.record(&second);
        assert_eq!(observation.notices.len(), 2);
        assert_eq!(observation.notices["automatic-1"], (first, 1));
        assert_eq!(observation.notices["automatic-2"], (second, 1));
    }

    #[test]
    fn observation_limits_and_count_overflow_fail_loudly() {
        let mut observation = NoticeObservation {
            limit: 1,
            ..Default::default()
        };
        let notice = observed_notice("automatic", "Card title");
        observation.record(&notice);
        observation.record(&observed_notice("explicit", "Recovery fixture notice"));
        assert_eq!(
            observation.error.as_deref(),
            Some("notice observation exceeded 1 identities")
        );
        assert_eq!(observation.notices.len(), 1);
        observation.error = None;
        observation.notices.get_mut(&notice.id).unwrap().1 = u64::MAX;
        observation.record(&notice);
        assert_eq!(
            observation.error.as_deref(),
            Some("notice persistence count overflow")
        );
        assert_eq!(observation.notices[&notice.id].1, u64::MAX);
    }

    #[test]
    fn a_shift_chord_matches_either_way_appkit_stores_it_and_nothing_else() {
        assert!(chord_is("z", COMMAND, "z", false), "Cmd+Z");
        assert!(
            chord_is("z", COMMAND | SHIFT, "z", true),
            "Cmd+Shift+Z by flag"
        );
        assert!(chord_is("Z", COMMAND, "z", true), "Cmd+Shift+Z by capital");
        assert!(
            !chord_is("z", COMMAND, "z", true),
            "Cmd+Z is not Redo's chord"
        );
        assert!(
            !chord_is("z", COMMAND | SHIFT, "z", false),
            "Redo's chord is not Cmd+Z"
        );
        assert!(
            !chord_is("Z", COMMAND, "z", false),
            "a capital is not Cmd+Z"
        );
        assert!(
            !chord_is("Z", COMMAND | SHIFT, "z", true),
            "Shift twice is no chord here"
        );
        assert!(
            !chord_is("[", COMMAND, "[", true),
            "a key with no capital is not its own Shift chord"
        );
    }
}
