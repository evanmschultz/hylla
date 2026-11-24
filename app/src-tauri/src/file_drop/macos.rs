//! Keeps a drop's files while AppKit is still performing it.
//!
//! wry reads only the file names off a drag and Tauri tells the page after the
//! drag has ended, by when a screenshot thumbnail's file is removed and a
//! promised file can no longer be asked for. Neither offers a hook inside the
//! drop, so `performDragOperation:` on wry's web view class is replaced, once
//! at startup, with one that keeps each item first and then runs wry's own,
//! which still sends Tauri its drop. Nothing else wry or WebKit does changes.

use std::panic::{AssertUnwindSafe, UnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::{NSArray, NSString};
use tauri::{AppHandle, Manager};

use super::{caught, holding_folder, keep_file, take, Item, REMOVED_BY_MACOS};

/// The pasteboard types that mark an item as a promised file: the current
/// promise API's and the older one's.
const PROMISE_TYPES: &[&str] = &[
    "com.apple.NSFilePromiseItemMetaData",
    "com.apple.pasteboard.promised-file-url",
    "com.apple.pasteboard.promised-file-content-type",
    "Apple files promise pasteboard type",
];

struct Hook {
    drops: PathBuf,
    original: Imp,
}

// SAFETY: `original` is a function pointer, and `drops` is Send + Sync.
unsafe impl Send for Hook {}
// SAFETY: as for `Send`.
unsafe impl Sync for Hook {}

static HOOK: OnceLock<Hook> = OnceLock::new();
static STATUS: OnceLock<Result<(), String>> = OnceLock::new();

type Perform = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;

/// `Ok` once drops are caught, else why not, in words for the person.
pub fn status() -> Result<(), String> {
    match STATUS.get() {
        Some(result) => result.clone(),
        None => Err("Hylla did not start catching dropped files.".to_owned()),
    }
}

/// Starts catching drops, keeping what would not last under `drops`. Called
/// once, from setup.
pub fn install(app: &AppHandle, drops: PathBuf) {
    let Some(main) = app.get_webview_window("main") else {
        record(Err("there is no main window to catch drops on".to_owned()));
        return;
    };
    let asked = main.with_webview(move |webview| {
        let view = webview.inner() as *mut AnyObject;
        // SAFETY: on the main thread, where wry hands over its live WKWebView.
        record(unsafe { install_on(view, drops) });
    });
    if let Err(e) = asked {
        record(Err(format!("the main web view could not be reached: {e}")));
    }
}

fn record(result: Result<(), String>) {
    let result = result.map_err(|why| format!("Hylla is not catching dropped files: {why}."));
    if let Err(why) = &result {
        log::error!("file drop: {why}");
    }
    if STATUS.set(result).is_err() {
        log::error!("file drop: installed twice; the first result is kept");
    }
}

fn class(name: &std::ffi::CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("AppKit class {name:?} missing"))
}

/// # Safety
/// Main thread only; `view` is a live WKWebView or null.
unsafe fn install_on(view: *mut AnyObject, drops: PathBuf) -> Result<(), String> {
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
        drops,
        original: ours.implementation(),
    })
    .map_err(|_| "the drop catcher was installed twice".to_owned())?;
    ours.set_implementation(std::mem::transmute::<Perform, Imp>(perform));
    Ok(())
}

/// Keeps the drop's items, then runs wry's own drop. A panic in either is
/// stopped here and the drop is refused: see [`refused`].
unsafe extern "C-unwind" fn perform(this: *mut AnyObject, sel: Sel, info: *mut AnyObject) -> Bool {
    // WHY AssertUnwindSafe: after a panic only `Bool::NO` is returned; the
    // pointers and the hook are not used again.
    let body = AssertUnwindSafe(|| {
        let hook = HOOK.get().expect("set before this IMP");
        caught(catch(&hook.drops, info));
        // SAFETY: `original` is the IMP this replaced, whose signature this is.
        let original = std::mem::transmute::<Imp, Perform>(hook.original);
        original(this, sel, info)
    });
    or_on_panic("a drop", refused, body)
}

/// A panicked drop's answer, `NO`: AppKit slides the drag back. What the drop
/// kept is let go, so the next drop's event cannot take it. A panic inside
/// wry's own drop may come after Tauri heard of the drop; its page then finds
/// nothing kept and uses the paths Tauri gave it. A copy already made in the
/// holding folder stays there until the sweep at a start removes it.
fn refused() -> Bool {
    quietly(|| drop(take()));
    Bool::NO
}

/// `body`'s answer, or `on_panic`'s when it panics, in a build whose panics
/// unwind; one that aborts on a panic catches nothing. AppKit calls [`perform`]
/// and Foundation the promise reader, and a Rust unwind must not cross their
/// frames. So the log line and the panic's payload are handled under their
/// own catch too.
fn or_on_panic<T>(
    what: &str,
    on_panic: impl FnOnce() -> T,
    body: impl FnOnce() -> T + UnwindSafe,
) -> T {
    std::panic::catch_unwind(body).unwrap_or_else(|payload| {
        quietly(AssertUnwindSafe(|| {
            let why = said(&*payload);
            log::error!("file drop: {what} panicked and was refused: {why}");
        }));
        quietly(AssertUnwindSafe(move || drop(payload)));
        on_panic()
    })
}

/// Runs `body` and stops any panic in it here. That panic's payload is
/// forgotten, not dropped: its own drop could panic again, and nothing may
/// unwind into AppKit.
fn quietly(body: impl FnOnce() + UnwindSafe) {
    if let Err(payload) = std::panic::catch_unwind(body) {
        std::mem::forget(payload);
    }
}

/// A panic's message, when it carries one.
fn said(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message")
}

/// Keeps each item of the drop `info` describes.
///
/// # Safety
/// Main thread only; `info` is a live NSDraggingInfo.
unsafe fn catch(drops: &Path, info: *mut AnyObject) -> Vec<Item> {
    let board: *mut AnyObject = msg_send![info, draggingPasteboard];
    if board.is_null() {
        return Vec::new();
    }
    let items: *mut NSArray<AnyObject> = msg_send![board, pasteboardItems];
    if items.is_null() {
        return Vec::new();
    }
    let holding = holding_folder(drops);
    // One receiver per promising item, in item order.
    let mut receivers = promise_receivers(board).into_iter();
    let mut out = Vec::new();
    for item in (*items).iter() {
        let types: *mut NSArray<NSString> = msg_send![&*item, types];
        let types: Vec<String> = if types.is_null() {
            Vec::new()
        } else {
            (*types).iter().map(|t| t.to_string()).collect()
        };
        let promise = types.iter().any(|t| PROMISE_TYPES.contains(&t.as_str()));
        let receiver = if promise { receivers.next() } else { None };
        let url: *mut NSString =
            msg_send![&*item, stringForType: &*NSString::from_str("public.file-url")];
        let kept = match (file_path(url), promise) {
            (Some(file), _) if file.exists() => keep_file(&file, &holding, REMOVED_BY_MACOS),
            (_, true) => match receiver {
                Some(receiver) => receive(receiver, &holding),
                None => Item::Problem(
                    "Hylla could not ask the app the file was dragged from for it.".to_owned(),
                ),
            },
            (Some(file), false) => keep_file(&file, &holding, REMOVED_BY_MACOS),
            // No file and no promise: Tauri's own drop says the drop had no path.
            (None, false) => continue,
        };
        log::info!("file drop: types {types:?} -> {kept:?}");
        out.push(kept);
    }
    out
}

/// The drag's promised files, one receiver per promising item.
///
/// # Safety
/// Main thread only; `board` is a live NSPasteboard.
unsafe fn promise_receivers(board: *mut AnyObject) -> Vec<Retained<AnyObject>> {
    let receiver = class(c"NSFilePromiseReceiver") as *const AnyClass as *const AnyObject;
    let classes: *mut AnyObject = msg_send![class(c"NSArray"), arrayWithObject: receiver];
    let found: *mut NSArray<AnyObject> = msg_send![
        board,
        readObjectsForClasses: classes,
        options: std::ptr::null_mut::<AnyObject>()
    ];
    if found.is_null() {
        return Vec::new();
    }
    (*found).iter().collect()
}

/// Asks `receiver`'s source to write its files into `holding`; they arrive on
/// a queue of their own, after the drop.
///
/// # Safety
/// Main thread only, inside the drop; `receiver` is a live NSFilePromiseReceiver.
unsafe fn receive(receiver: Retained<AnyObject>, holding: &Path) -> Item {
    if let Err(e) = std::fs::create_dir_all(holding) {
        return Item::Problem(format!(
            "Hylla could not make a folder for the dropped file: {e}."
        ));
    }
    let names: *mut NSArray<AnyObject> = msg_send![&*receiver, fileTypes];
    let count = if names.is_null() {
        1
    } else {
        (*names).count().max(1)
    };
    let (tx, files) = tokio::sync::mpsc::unbounded_channel();
    let queue: Retained<AnyObject> = msg_send![class(c"NSOperationQueue"), new];
    // The reader holds the receiver and its queue until the last file arrives.
    let held = (receiver.clone(), queue.clone());
    let reader = RcBlock::new(move |url: *mut AnyObject, error: *mut AnyObject| {
        let _ = &held;
        // WHY AssertUnwindSafe: after a panic only the problem below is sent;
        // `url` and `error` are not read again.
        let arrived = AssertUnwindSafe(|| {
            if error.is_null() {
                let path: *mut NSString = if url.is_null() {
                    std::ptr::null_mut()
                } else {
                    msg_send![url, path]
                };
                if path.is_null() {
                    Err("The app the file was dragged from sent no file.".to_owned())
                } else {
                    Ok(PathBuf::from((*path).to_string()))
                }
            } else {
                let why: *mut NSString = msg_send![error, localizedDescription];
                let why = if why.is_null() {
                    "no reason given".to_owned()
                } else {
                    (*why).to_string()
                };
                Err(format!(
                    "The app the file was dragged from could not send it: {why}"
                ))
            }
        });
        let sent = or_on_panic(
            "a promised file's arrival",
            || Err("Hylla failed while taking the file the app sent.".to_owned()),
            arrived,
        );
        // WHY ignored: the page has stopped waiting, and said so already.
        let _ = tx.send(sent);
    });
    let dir = NSString::from_str(&holding.display().to_string());
    let dest: Retained<AnyObject> =
        msg_send![class(c"NSURL"), fileURLWithPath: &*dir, isDirectory: Bool::YES];
    let options: Retained<AnyObject> = msg_send![class(c"NSDictionary"), dictionary];
    let _: () = msg_send![
        &*receiver,
        receivePromisedFilesAtDestination: &*dest,
        options: &*options,
        operationQueue: &*queue,
        reader: &*reader
    ];
    Item::Promised { files, count }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A drop whose handling panics is refused, lets go of what it kept, and
    /// the panic goes no further. No test installs the hook, so the handler's
    /// first step panics.
    #[test]
    fn a_drop_that_panics_is_refused_and_the_panic_stops_there() {
        assert!(HOOK.get().is_none(), "a test installed the drop hook");
        caught(vec![Item::Problem("kept by the refused drop".to_owned())]);
        // SAFETY: the null view and drag are never messaged: the handler
        // panics before it reads them.
        let answer = unsafe {
            perform(
                std::ptr::null_mut(),
                sel!(performDragOperation:),
                std::ptr::null_mut(),
            )
        };
        assert!(!answer.as_bool(), "a panicked drop must be refused");
        assert!(
            take().is_none(),
            "a refused drop's items must not wait for the next drop"
        );
    }

    /// A body that returns gives its own answer; one that panics gives the
    /// safe one.
    #[test]
    fn only_a_panic_gives_the_safe_answer() {
        assert_eq!(or_on_panic("a test", || 0, || 7), 7);
        let panicked: i32 = or_on_panic("a test", || 0, || panic!("a test panic"));
        assert_eq!(panicked, 0);
        let promised: Result<PathBuf, String> = or_on_panic(
            "a test",
            || Err("refused".to_owned()),
            || panic!("a test panic"),
        );
        assert_eq!(promised, Err("refused".to_owned()));
    }

    /// A panic's message is read whether it was a literal or formatted.
    #[test]
    fn a_panics_message_is_read() {
        let literal: Box<dyn std::any::Any + Send> = Box::new("literal");
        let formatted: Box<dyn std::any::Any + Send> = Box::new("formatted 1".to_owned());
        let other: Box<dyn std::any::Any + Send> = Box::new(1_u8);
        assert_eq!(said(&*literal), "literal");
        assert_eq!(said(&*formatted), "formatted 1");
        assert_eq!(said(&*other), "no message");
    }
}
