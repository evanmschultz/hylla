//! Catches a drop on the web view while AppKit is still performing it.
//!
//! wry, under Tauri, reads only the old file-name list off a drag and hands it
//! to Tauri, which posts it to its event loop: by the time the page hears of
//! the drop, the drag has ended, a screenshot thumbnail's staging file is
//! deleted, and a promised file can no longer be asked for. Neither wry nor
//! Tauri offers a hook inside the drop, so this replaces the implementation of
//! `performDragOperation:` on wry's web view class with one that keeps every
//! item first (`super::plan`, `super::keep`) and then runs wry's own, which
//! still sends Tauri its drop. Only that one method on that one class is
//! replaced, once, at startup; everything wry and WebKit do is untouched.
//!
//! The upstream fix is for wry to read each item itself inside the drop and
//! hand Tauri paths that last; once it does, this file goes.

use std::path::PathBuf;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{msg_send, sel, Encode, Encoding};
use objc2_foundation::{NSArray, NSString};
use tauri::{AppHandle, Emitter, Manager};

use super::{
    keep, plan, write_png, DropFolder, FileDrop, ItemFacts, Kept, PictureKind, Plan, Position,
    Promises, TemporaryRoots, EVENT,
};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
}
// SAFETY: the layout of CGPoint.
unsafe impl Encode for Point {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Size {
    pub(crate) width: f64,
    pub(crate) height: f64,
}
// SAFETY: the layout of CGSize.
unsafe impl Encode for Size {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rect {
    pub(crate) origin: Point,
    pub(crate) size: Size,
}
// SAFETY: the layout of CGRect.
unsafe impl Encode for Rect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
}

/// An AppKit or Foundation class every supported macOS has.
pub(crate) fn class(name: &std::ffi::CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("AppKit class {name:?} missing"))
}

/// The pasteboard types that mark an item as a promised file: the current
/// promise API's and the older one's.
const PROMISE_TYPES: &[&str] = &[
    "com.apple.NSFilePromiseItemMetaData",
    "com.apple.pasteboard.promised-file-url",
    "com.apple.pasteboard.promised-file-content-type",
    "Apple files promise pasteboard type",
];

/// WHY not receivable: asking a source for its promised file takes an
/// Objective-C block (`NSFilePromiseReceiver`'s reader), and the crate that
/// builds one, `block2`, is not yet approved as a direct dependency (DL-382).
/// Until it is, a promise with no picture beside it is said to the person.
const PROMISES: Promises = Promises::NotReceivable;

/// `NSBitmapImageFileTypePNG`, from `NSBitmapImageRep.h`.
const PNG_FILE_TYPE: usize = 4;

struct Hook {
    app: AppHandle,
    drops: PathBuf,
    temporary: TemporaryRoots,
    original: Imp,
}

// SAFETY: `original` is a function pointer, and the rest is Send + Sync.
unsafe impl Send for Hook {}
// SAFETY: as for `Send`.
unsafe impl Sync for Hook {}

static HOOK: OnceLock<Hook> = OnceLock::new();
static STATUS: OnceLock<Result<(), String>> = OnceLock::new();

type Perform = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;

/// Whether drops are caught: `Ok` once installed, the reason otherwise.
pub fn status() -> Result<bool, String> {
    match STATUS.get() {
        Some(Ok(())) => Ok(true),
        Some(Err(why)) => Err(why.clone()),
        None => Err("Hylla did not start catching dropped files.".to_owned()),
    }
}

/// Starts catching drops on every web view, keeping what would not last in
/// `drops`. Called once, on the main thread, from setup.
pub fn install(app: &AppHandle, drops: PathBuf) {
    let Some(main) = app.get_webview_window("main") else {
        record(Err("there is no main window to catch drops on".to_owned()));
        return;
    };
    let handle = app.clone();
    let asked = main.with_webview(move |webview| {
        let view = webview.inner() as *mut AnyObject;
        // SAFETY: on the main thread, where wry hands over its live WKWebView.
        record(unsafe { install_on(view, handle, drops) });
    });
    if let Err(e) = asked {
        record(Err(format!("the main web view could not be reached: {e}")));
    }
}

fn record(result: Result<(), String>) {
    if let Err(why) = &result {
        log::error!("file drop: not catching drops: {why}");
    }
    if STATUS.set(result).is_err() {
        log::error!("file drop: installed twice; the first result is kept");
    }
}

/// # Safety
/// Main thread only; `view` is a live WKWebView or null.
unsafe fn install_on(view: *mut AnyObject, app: AppHandle, drops: PathBuf) -> Result<(), String> {
    if view.is_null() {
        return Err("the main window has no web view".to_owned());
    }
    let webkit = class(c"WKWebView");
    // The class directly under WKWebView is wry's own: key-value observing may
    // have put a subclass of it on the view, and wry names it by version.
    let mut wry = (*view).class();
    loop {
        match wry.superclass() {
            Some(sup) if std::ptr::eq(sup, webkit) => break,
            Some(sup) => wry = sup,
            None => return Err("the web view is not a WKWebView".to_owned()),
        }
    }
    let sel = sel!(performDragOperation:);
    let ours = wry
        .instance_method(sel)
        .ok_or("the web view has no performDragOperation:")?;
    let webkits = webkit
        .instance_method(sel)
        .ok_or("WKWebView has no performDragOperation:")?;
    if ours.implementation() as usize == webkits.implementation() as usize {
        return Err(format!(
            "{} no longer handles drops itself; the drop catcher needs updating",
            wry.name().to_string_lossy()
        ));
    }
    HOOK.set(Hook {
        app,
        drops,
        temporary: TemporaryRoots::system(),
        original: ours.implementation(),
    })
    .map_err(|_| "the drop catcher was installed twice".to_owned())?;
    ours.set_implementation(std::mem::transmute::<Perform, Imp>(perform));
    log::info!(
        "file drop: catching drops on {}",
        wry.name().to_string_lossy()
    );
    Ok(())
}

unsafe extern "C-unwind" fn perform(this: *mut AnyObject, sel: Sel, info: *mut AnyObject) -> Bool {
    let hook = HOOK.get().expect("set before this IMP");
    catch(hook, this, info);
    // SAFETY: `original` is the IMP this replaced, whose signature this is.
    let original = std::mem::transmute::<Imp, Perform>(hook.original);
    original(this, sel, info)
}

/// Keeps every item of the drop `info` performs on `view`, then tells the page
/// from another thread: delivering an event reaches back into Tauri's event
/// loop, which is busy delivering this drop.
///
/// # Safety
/// Main thread only; `view` is the live web view and `info` its NSDraggingInfo.
unsafe fn catch(hook: &Hook, view: *mut AnyObject, info: *mut AnyObject) {
    let board: *mut AnyObject = msg_send![info, draggingPasteboard];
    let at: Point = msg_send![info, draggingLocation];
    let frame: Rect = msg_send![view, frame];
    // The point wry gives Tauri, so the page reads both the same way.
    let position = Position {
        x: at.x.trunc(),
        y: (frame.size.height - at.y).trunc(),
    };
    let items = read_items(board);
    let folder = DropFolder::new(&hook.drops);
    let kept: Vec<Kept> = items
        .iter()
        .map(|item| {
            let plan = plan(&item.facts, &hook.temporary, PROMISES);
            keep(&plan, &folder).unwrap_or_else(|| match plan {
                Plan::WritePicture(kind) => picture(item.item.as_deref(), kind, &folder),
                // Only reached once PROMISES says a promise can be received.
                _ => Kept::NotKept {
                    problem: "Hylla cannot receive files sent by this app yet.".to_owned(),
                },
            })
        })
        .collect();
    for (item, kept) in items.iter().zip(&kept) {
        log::info!("file drop: types {:?} -> {kept:?}", item.types);
    }
    let drop = FileDrop::new(position, kept);
    let window: *mut AnyObject = msg_send![view, window];
    let window = window as usize;
    let app = hook.app.clone();
    // One short thread per drop a person makes; it ends once the page is told.
    let spawned = std::thread::Builder::new()
        .name("file-drop".to_owned())
        .spawn(move || deliver(&app, window, &drop));
    if let Err(e) = spawned {
        log::error!("file drop: the page was not told of a drop: {e}");
    }
}

/// Sends `drop` to the window whose NSWindow is `window`.
fn deliver(app: &AppHandle, window: usize, drop: &FileDrop) {
    for (label, w) in app.webview_windows() {
        if w.ns_window().map(|p| p as usize).ok() == Some(window) {
            if let Err(e) = app.emit_to(label.as_str(), EVENT, drop) {
                log::error!("file drop: the page was not told of a drop: {e}");
            }
            return;
        }
    }
    log::error!("file drop: a drop landed on a window Hylla does not know");
}

struct DraggedItem {
    facts: ItemFacts,
    types: Vec<String>,
    item: Option<Retained<AnyObject>>,
}

/// Each item on the drag's pasteboard, with what it offers.
///
/// # Safety
/// Main thread only; `board` is a live NSPasteboard or null.
unsafe fn read_items(board: *mut AnyObject) -> Vec<DraggedItem> {
    if board.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let items: *mut NSArray<AnyObject> = msg_send![board, pasteboardItems];
    if !items.is_null() {
        for item in (*items).iter() {
            let types: *mut NSArray<NSString> = msg_send![&*item, types];
            let types: Vec<String> = if types.is_null() {
                Vec::new()
            } else {
                (*types).iter().map(|t| t.to_string()).collect()
            };
            let url: *mut NSString =
                msg_send![&*item, stringForType: &*NSString::from_str("public.file-url")];
            let has = |t: &str| types.iter().any(|x| x == t);
            let facts = ItemFacts {
                file: file_path(url),
                promise: PROMISE_TYPES.iter().any(|t| has(t)),
                picture: if has("public.png") {
                    Some(PictureKind::Png)
                } else if has("public.tiff") {
                    Some(PictureKind::Tiff)
                } else {
                    None
                },
            };
            out.push(DraggedItem {
                facts,
                types,
                item: Some(item.clone()),
            });
        }
    }
    // A drag written in the old file-name list alone has no per-item file URL.
    if out.iter().all(|i| i.facts.file.is_none()) {
        let names = NSString::from_str("NSFilenamesPboardType");
        let list: *mut AnyObject = msg_send![board, propertyListForType: &*names];
        let is_array: Bool = if list.is_null() {
            Bool::NO
        } else {
            msg_send![list, isKindOfClass: class(c"NSArray")]
        };
        if is_array.as_bool() {
            let list = &*(list as *mut NSArray<AnyObject>);
            let files: Vec<DraggedItem> = list
                .iter()
                .filter_map(|p| {
                    let is_string: Bool = msg_send![&*p, isKindOfClass: class(c"NSString")];
                    is_string.as_bool().then(|| {
                        let p = &*(Retained::as_ptr(&p) as *const NSString);
                        DraggedItem {
                            facts: ItemFacts {
                                file: Some(PathBuf::from(p.to_string())),
                                ..Default::default()
                            },
                            types: vec!["NSFilenamesPboardType".to_owned()],
                            item: None,
                        }
                    })
                })
                .collect();
            if !files.is_empty() {
                return files;
            }
        }
    }
    out
}

/// The path a `file://` URL string names, a file-reference URL included.
///
/// # Safety
/// Main thread only; `url` is a live NSString or null.
unsafe fn file_path(url: *mut NSString) -> Option<PathBuf> {
    if url.is_null() {
        return None;
    }
    let url: *mut AnyObject = msg_send![class(c"NSURL"), URLWithString: &*url];
    if url.is_null() {
        return None;
    }
    let url: *mut AnyObject = msg_send![url, filePathURL];
    if url.is_null() {
        return None;
    }
    let path: *mut NSString = msg_send![url, path];
    (!path.is_null()).then(|| PathBuf::from((*path).to_string()))
}

/// Writes an item's picture bytes into `folder` as a PNG.
///
/// # Safety
/// Main thread only; `item` is a live NSPasteboardItem or None.
unsafe fn picture(item: Option<&AnyObject>, kind: PictureKind, folder: &DropFolder) -> Kept {
    let unreadable = || Kept::NotKept {
        problem: "The dropped picture could not be read.".to_owned(),
    };
    let Some(item) = item else {
        return unreadable();
    };
    let ty = NSString::from_str(match kind {
        PictureKind::Png => "public.png",
        PictureKind::Tiff => "public.tiff",
    });
    let data: *mut AnyObject = msg_send![item, dataForType: &*ty];
    if data.is_null() {
        return unreadable();
    }
    let png = match kind {
        PictureKind::Png => data,
        PictureKind::Tiff => {
            let rep: *mut AnyObject = msg_send![class(c"NSBitmapImageRep"), imageRepWithData: data];
            if rep.is_null() {
                return unreadable();
            }
            let none: *mut AnyObject = msg_send![class(c"NSDictionary"), dictionary];
            let png: *mut AnyObject =
                msg_send![rep, representationUsingType: PNG_FILE_TYPE, properties: none];
            if png.is_null() {
                return unreadable();
            }
            png
        }
    };
    write_png(&bytes(png), folder)
}

/// An NSData's bytes.
///
/// # Safety
/// `data` is a live NSData.
unsafe fn bytes(data: *mut AnyObject) -> Vec<u8> {
    let len: usize = msg_send![data, length];
    let ptr: *const std::ffi::c_void = msg_send![data, bytes];
    if len == 0 || ptr.is_null() {
        return Vec::new();
    }
    std::slice::from_raw_parts(ptr.cast::<u8>(), len).to_vec()
}
