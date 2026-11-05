//! A full-screen markup screen for a file from a card, opening straight into
//! drawing with Apple's PencilKit tools (DL-577, DL-585, DL-664). Each marked
//! copy the person saves is written into a
//! folder the caller names; the file opened is never written.
//!
//! The app reaches the viewer through [`Viewer`] alone: the plugin grants the
//! webview no markup command, so what is opened and where its copies go is
//! always the app's own markup store's to decide.
//!
//! The plugin also holds an ink pad (DL-692): handwriting with Apple Pencil,
//! read into text on the device by Apple's Vision. The webview calls it
//! directly, through [`ink_available`] and [`ink_write`], as any host of the
//! handwriting ability may; where a kept ink picture goes is the plugin's to
//! decide, never the page's. The page reads or deletes a kept picture only by
//! the exact path the pad answered with ([`ink_read`], [`ink_discard`]), so
//! these commands can reach no other file.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{json, Value};
use tauri::{
    ipc::{InvokeError, Response},
    plugin::{Builder, TauriPlugin},
    AppHandle, Runtime, State,
};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_hylla_markup);

/// The viewer, held as app state on iOS.
pub struct Viewer<R: Runtime> {
    #[cfg(target_os = "ios")]
    handle: tauri::plugin::PluginHandle<R>,
    #[cfg(not(target_os = "ios"))]
    _runtime: std::marker::PhantomData<fn() -> R>,
}

impl<R: Runtime> Viewer<R> {
    /// Shows `file` full screen and answers once the person closes it. Every
    /// copy saved meanwhile is already in `copies` by then, named
    /// `<stem>-markup.<ext>`: the app names copies, as only it knows the
    /// person's name for the file.
    ///
    /// # Errors
    /// The viewer could not be shown, such as while another file is open.
    #[cfg(target_os = "ios")]
    pub async fn open(&self, file: &Path, copies: &Path, stem: &str) -> Result<(), String> {
        let _: serde_json::Value = self
            .handle
            .run_mobile_plugin_async(
                "open",
                serde_json::json!({ "path": file, "saveDir": copies, "stem": stem }),
            )
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Off iOS there is no viewer to show.
    ///
    /// # Errors
    /// Always.
    #[cfg(not(target_os = "ios"))]
    pub async fn open(&self, _file: &Path, _copies: &Path, _stem: &str) -> Result<(), String> {
        Err("Apple's viewer is on iPhone and iPad only.".to_owned())
    }
}

/// Why the ink pad wrote no text. The page reads [`InkError::code`] to tell a
/// person who closed the pad from a refusal it must show; the message is what
/// it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InkError {
    /// Not on iOS: there is no Pencil and no Vision here.
    NotHere,
    /// The app's own folder for a kept ink picture could not be found.
    NoFolder(String),
    /// The pad refused or failed, in its own code and words: the person
    /// closed it (`cancelled`), it is not an iPad, Vision reads none of the
    /// device's languages, and so on.
    Pad { code: String, message: String },
    /// The pad never answered with this exact path, or it has been discarded.
    NotKept,
    /// The pad answered with this path, and its file has since gone.
    Gone,
    /// The file is there and could not be read.
    Unreadable(String),
    /// The file could not be deleted, so the path stays issued.
    NotRemoved(String),
}

impl InkError {
    /// The refusal's name, for the page to branch on.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::NotHere => "notHere",
            Self::NoFolder(_) => "noFolder",
            Self::Pad { code, .. } => code,
            Self::NotKept => "notKept",
            Self::Gone => "inkGone",
            Self::Unreadable(_) => "inkUnreadable",
            Self::NotRemoved(_) => "inkNotRemoved",
        }
    }
}

impl fmt::Display for InkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotHere => f.write_str("Handwriting opens on an iPad only."),
            Self::NoFolder(why) => {
                write!(f, "Hylla has no folder to keep the handwriting in: {why}")
            }
            Self::Pad { message, .. } => f.write_str(message),
            Self::NotKept => f.write_str("Hylla did not keep that picture."),
            Self::Gone => f.write_str("The kept picture is gone from this iPad."),
            Self::Unreadable(why) => write!(f, "Hylla could not read the kept picture: {why}"),
            Self::NotRemoved(why) => write!(f, "Hylla could not remove the kept picture: {why}"),
        }
    }
}

impl std::error::Error for InkError {}

/// The page hears `{ code, message }`, so it branches on the code and shows
/// the message, never parsing the words.
impl From<InkError> for InvokeError {
    fn from(e: InkError) -> Self {
        InvokeError(json!({ "code": e.code(), "message": e.to_string() }))
    }
}

/// Whether this device can take handwriting: an iPad whose Vision reads text.
/// Off iOS, `false`: there is nothing to ask.
///
/// # Errors
/// [`InkError`]: on iOS, the pad failed to say, in its own code and words, so
/// the page can show why rather than hide the button with nothing to say.
#[tauri::command]
async fn ink_available<R: Runtime>(app: AppHandle<R>) -> Result<bool, InkError> {
    available(&app).await
}

/// Reads the native answer apart from the call, as the call itself compiles
/// only for a device.
#[cfg(any(target_os = "ios", test))]
fn availability(answer: Result<Value, InkError>) -> Result<bool, InkError> {
    let answer = answer?;
    answer
        .get("available")
        .and_then(Value::as_bool)
        .ok_or_else(|| InkError::Pad {
            code: "badAnswer".to_owned(),
            message: format!("The ink pad did not say whether it can take handwriting: {answer}"),
        })
}

/// The kept pictures the pad answered with during this run, as the exact
/// strings it answered: comparing strings leaves no path to parse, and so no
/// respelling that reaches past them.
#[derive(Default)]
pub struct KeptInk(Mutex<HashSet<String>>);

impl KeptInk {
    fn paths(&self) -> MutexGuard<'_, HashSet<String>> {
        // Only a whole insert or remove happens under this lock, so a panic
        // elsewhere cannot leave the set half-written.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Reads the native answer apart from the call, as the call itself compiles
/// only for a device. A picture the set never heard of could never be read, so
/// an answer naming one badly is a failure now, not a missing picture later.
#[cfg(any(target_os = "ios", test))]
fn issued_ink(kept: &KeptInk, answer: Result<Value, InkError>) -> Result<Value, InkError> {
    let answer = answer?;
    match answer.get("inkPath") {
        None | Some(Value::Null) => {}
        Some(Value::String(path)) => {
            kept.paths().insert(path.clone());
        }
        Some(other) => {
            return Err(InkError::Pad {
                code: "badAnswer".to_owned(),
                message: format!("The ink pad named a kept picture Hylla cannot read: {other}"),
            });
        }
    }
    Ok(answer)
}

/// One rule for every native failure, so a failed check and a failed write
/// reach the page by the same code and words.
#[cfg(target_os = "ios")]
fn pad_error(e: tauri::plugin::mobile::PluginInvokeError) -> InkError {
    match e {
        tauri::plugin::mobile::PluginInvokeError::InvokeRejected(r) => InkError::Pad {
            code: r.code.unwrap_or_else(|| "failed".to_owned()),
            message: r
                .message
                .unwrap_or_else(|| "The ink pad failed and said nothing.".to_owned()),
        },
        other => InkError::Pad {
            code: "failed".to_owned(),
            message: other.to_string(),
        },
    }
}

#[cfg(target_os = "ios")]
async fn available<R: Runtime>(app: &AppHandle<R>) -> Result<bool, InkError> {
    use tauri::Manager;
    let viewer = app.try_state::<Viewer<R>>().ok_or(InkError::NotHere)?;
    availability(
        viewer
            .handle
            .run_mobile_plugin_async::<Value>("inkAvailable", json!({}))
            .await
            .map_err(pad_error),
    )
}

#[cfg(not(target_os = "ios"))]
async fn available<R: Runtime>(_app: &AppHandle<R>) -> Result<bool, InkError> {
    Ok(false)
}

/// Opens the ink pad full screen, and answers once the person has checked the
/// text read from their writing and chosen "Use text": `{ text }`, plus
/// `inkPath`, the kept picture of the ink, when the pad's "Keep handwriting"
/// switch was on. `keep_ink` is where
/// that switch starts; `takes_files` says whether the box can take a picture
/// at all, and has no default, as a wrong guess offers a keep nothing can take.
///
/// # Errors
/// [`InkError`]: off iOS, a folder that cannot be found, or the pad's own
/// refusal, closing included.
#[tauri::command]
async fn ink_write<R: Runtime>(
    app: AppHandle<R>,
    keep_ink: bool,
    takes_files: bool,
) -> Result<Value, InkError> {
    write(&app, keep_ink, takes_files).await
}

#[cfg(target_os = "ios")]
async fn write<R: Runtime>(
    app: &AppHandle<R>,
    keep_ink: bool,
    takes_files: bool,
) -> Result<Value, InkError> {
    use tauri::Manager;
    let viewer = app.try_state::<Viewer<R>>().ok_or(InkError::NotHere)?;
    let kept = app.state::<KeptInk>();
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| InkError::NoFolder(e.to_string()))?
        .join("ink");
    issued_ink(
        &kept,
        viewer
            .handle
            .run_mobile_plugin_async::<Value>("inkWrite", pad_args(keep_ink, takes_files, &dir))
            .await
            .map_err(pad_error),
    )
}

/// The arguments the native pad decodes, by the names its `InkWriteArgs`
/// requires. Apart from the call, as the call itself compiles only for a
/// device, so a host test sees that `takesFiles` is sent.
#[cfg(any(target_os = "ios", test))]
fn pad_args(keep_ink: bool, takes_files: bool, dir: &Path) -> Value {
    json!({ "keepInk": keep_ink, "takesFiles": takes_files, "saveDir": dir })
}

#[cfg(not(target_os = "ios"))]
async fn write<R: Runtime>(
    _app: &AppHandle<R>,
    _keep_ink: bool,
    _takes_files: bool,
) -> Result<Value, InkError> {
    Err(InkError::NotHere)
}

/// The bytes of a kept picture, raw, as JSON would swell a page of handwriting
/// several times over. It stays issued, so a refused save can read it again.
///
/// # Errors
/// [`InkError::NotKept`] for any path the pad did not answer with, whether or
/// not a file is there; [`InkError::Gone`] or [`InkError::Unreadable`] for one
/// it did.
#[tauri::command]
async fn ink_read(kept: State<'_, KeptInk>, path: String) -> Result<Response, InkError> {
    if !kept.paths().contains(&path) {
        return Err(InkError::NotKept);
    }
    match std::fs::read(&path) {
        Ok(bytes) => Ok(Response::new(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(InkError::Gone),
        Err(e) => Err(InkError::Unreadable(e.to_string())),
    }
}

/// Deletes a kept picture and ends its path. Already gone is the end this asks
/// for. A file that could not be deleted keeps its path, so it is not left on
/// the iPad with no way to try again.
///
/// # Errors
/// [`InkError::NotKept`] for any path the pad did not answer with, and the file
/// stays; [`InkError::NotRemoved`] when the delete itself failed.
#[tauri::command]
async fn ink_discard(kept: State<'_, KeptInk>, path: String) -> Result<(), InkError> {
    let mut paths = kept.paths();
    if !paths.contains(&path) {
        return Err(InkError::NotKept);
    }
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(InkError::NotRemoved(e.to_string())),
    }
    paths.remove(&path);
    Ok(())
}

/// The plugin: on iOS it registers the viewer and manages a [`Viewer`]; on
/// every target it answers the ink commands.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("hylla-markup")
        .invoke_handler(tauri::generate_handler![
            ink_available,
            ink_write,
            ink_read,
            ink_discard
        ])
        .setup(|app, _api| {
            use tauri::Manager;
            app.manage(KeptInk::default());
            #[cfg(target_os = "ios")]
            {
                let handle = _api.register_ios_plugin(init_plugin_hylla_markup)?;
                app.manage(Viewer { handle });
            }
            Ok(())
        })
        .build()
}

#[cfg(all(test, not(target_os = "ios")))]
mod tests {
    use std::path::{Path, PathBuf};

    use serde_json::{json, Value};
    use tauri::ipc::InvokeResponseBody;
    use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
    use tauri::Manager;

    const READ: &str = "plugin:hylla-markup|ink_read";
    const DISCARD: &str = "plugin:hylla-markup|ink_discard";

    fn webview() -> (tauri::App<MockRuntime>, tauri::WebviewWindow<MockRuntime>) {
        // The phone's capability files grant these; the mock context carries
        // none. The absent name is granted too, so its refusal is the plugin's.
        let mut context = mock_context(noop_assets());
        for cmd in [
            "ink_available",
            "ink_write",
            "ink_read",
            "ink_discard",
            "ink_nothing",
        ] {
            context.runtime_authority_mut().__allow_command(
                format!("plugin:hylla-markup|{cmd}"),
                tauri::utils::acl::ExecutionContext::Local,
            );
        }
        let app = mock_builder()
            .plugin(super::init())
            .build(context)
            .expect("mock app");
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock webview");
        (app, webview)
    }

    /// The webview's call, through the same IPC route a page takes.
    fn invoke(
        webview: &tauri::WebviewWindow<MockRuntime>,
        cmd: &str,
        args: Value,
    ) -> Result<Value, Value> {
        invoke_body(webview, cmd, args)
            .map(|body| body.deserialize::<Value>().expect("a JSON answer"))
    }

    /// A picture's bytes as the page gets them: raw, since JSON would swell a
    /// page of handwriting several times over.
    fn read_bytes(
        webview: &tauri::WebviewWindow<MockRuntime>,
        path: &str,
    ) -> Result<Vec<u8>, Value> {
        invoke_body(webview, READ, json!({ "path": path })).map(|body| match body {
            InvokeResponseBody::Raw(bytes) => bytes,
            InvokeResponseBody::Json(text) => panic!("raw bytes, not JSON: {text}"),
        })
    }

    fn invoke_body(
        webview: &tauri::WebviewWindow<MockRuntime>,
        cmd: &str,
        args: Value,
    ) -> Result<InvokeResponseBody, Value> {
        let request = tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().expect("mock ipc url"),
            body: tauri::ipc::InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        tauri::test::get_ipc_response(webview, request)
    }

    /// A real folder for a test's pictures, as the commands act on real files.
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hylla-ink-{test}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a folder for the test");
            Self(dir)
        }

        fn picture(&self, name: &str, bytes: &[u8]) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).expect("a picture on disk");
            path.to_str().expect("a UTF-8 path").to_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            // A test's temp folder left behind harms nothing, and a panic here
            // would hide the failure the test is reporting.
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// What the iOS arm of `ink_write` does with the pad's answer; the arm
    /// itself compiles only for a device.
    fn issue(app: &tauri::App<MockRuntime>, path: &str) {
        let kept = app.state::<super::KeptInk>();
        super::issued_ink(&kept, Ok(json!({ "text": "written", "inkPath": path })))
            .expect("an answer with a picture");
    }

    fn issued(kept: &super::KeptInk) -> Vec<String> {
        let mut paths: Vec<String> = kept
            .0
            .lock()
            .expect("the kept set")
            .iter()
            .cloned()
            .collect();
        paths.sort();
        paths
    }

    fn code(refused: &Value) -> &Value {
        &refused["code"]
    }

    fn exists(path: &str) -> bool {
        Path::new(path).exists()
    }

    /// Off iOS there is no Pencil and no Vision: the page asks and hears "no",
    /// never an error it would have to tell apart from a broken build.
    #[test]
    fn off_ios_ink_is_not_available() {
        let (_app, webview) = webview();
        assert_eq!(
            invoke(&webview, "plugin:hylla-markup|ink_available", json!({})),
            Ok(json!(false))
        );
    }

    /// Off iOS a page that writes anyway is refused by name, so it can show
    /// why, and nothing is written whatever it asked to keep.
    #[test]
    fn off_ios_ink_write_is_refused_by_name() {
        let (_app, webview) = webview();
        for (keep, takes) in [(false, false), (false, true), (true, true)] {
            let refused = invoke(
                &webview,
                "plugin:hylla-markup|ink_write",
                json!({ "keepInk": keep, "takesFiles": takes }),
            )
            .expect_err("off iOS the ink pad is never shown");
            assert_eq!(refused["code"], json!("notHere"), "{refused}");
            assert_eq!(
                refused["message"],
                json!("Handwriting opens on an iPad only."),
                "{refused}"
            );
        }
    }

    /// A page that does not say would have the pad offer a keep its box may
    /// not be able to take, so the call is refused rather than given a default.
    #[test]
    fn a_write_that_does_not_say_whether_the_box_takes_files_is_refused() {
        let (_app, webview) = webview();
        let refused = invoke(
            &webview,
            "plugin:hylla-markup|ink_write",
            json!({ "keepInk": false }),
        )
        .expect_err("a required argument is missing");
        assert!(refused.to_string().contains("takesFiles"), "{refused}");
    }

    /// The native pad refuses to decode a call without `takesFiles`, so the
    /// write must send it, by that name and as the page said it.
    #[test]
    fn the_native_write_sends_takes_files_by_name() {
        let dir = Path::new("/data/ink");
        for (keep, takes) in [(false, false), (true, false), (false, true), (true, true)] {
            assert_eq!(
                super::pad_args(keep, takes, dir),
                json!({ "keepInk": keep, "takesFiles": takes, "saveDir": "/data/ink" })
            );
        }
    }

    /// Only a path the pad itself answered with may ever be read or deleted,
    /// and only the very string it answered: nothing parses it.
    #[test]
    fn a_kept_picture_in_the_native_answer_is_issued_by_its_exact_string() {
        let kept = super::KeptInk::default();
        let answer = json!({ "text": "written", "inkPath": "/data/ink/../ink/ink-1.png" });
        assert_eq!(super::issued_ink(&kept, Ok(answer.clone())), Ok(answer));
        assert_eq!(issued(&kept), ["/data/ink/../ink/ink-1.png"]);
    }

    /// The page reads a null `inkPath` as no picture, so the set must agree.
    #[test]
    fn an_answer_with_no_picture_issues_nothing() {
        let kept = super::KeptInk::default();
        for answer in [
            json!({ "text": "written" }),
            json!({ "text": "written", "inkPath": null }),
        ] {
            assert_eq!(super::issued_ink(&kept, Ok(answer.clone())), Ok(answer));
        }
        assert!(issued(&kept).is_empty());
    }

    /// A picture the set never heard of could never be read: said now, it
    /// names the defect, rather than later as a picture that is not kept.
    #[test]
    fn an_ink_path_that_is_not_a_string_is_a_typed_failure() {
        let kept = super::KeptInk::default();
        for ink_path in [json!(42), json!(true), json!({}), json!(["/a.png"])] {
            let answer = json!({ "text": "written", "inkPath": ink_path });
            let refused = super::issued_ink(&kept, Ok(answer.clone())).expect_err("an unread path");
            assert_eq!(refused.code(), "badAnswer", "{answer}");
        }
        assert!(issued(&kept).is_empty());
    }

    #[test]
    fn a_native_failure_passes_through_and_issues_nothing() {
        let kept = super::KeptInk::default();
        let failed = super::InkError::Pad {
            code: "cancelled".to_owned(),
            message: "The ink pad was closed.".to_owned(),
        };
        assert_eq!(super::issued_ink(&kept, Err(failed.clone())), Err(failed));
        assert!(issued(&kept).is_empty());
    }

    /// The commands answer on every target, so what they read must exist on
    /// every target, or a page off iOS would crash the command, not be refused.
    #[test]
    fn the_kept_set_is_there_off_ios_too() {
        let (app, _webview) = webview();
        assert!(app.try_state::<super::KeptInk>().is_some());
    }

    /// The set is what stops the page reading any file by naming it. The file
    /// is really there, so the refusal cannot be a missing file's.
    #[test]
    fn ink_read_refuses_a_path_never_issued_though_the_file_exists() {
        let (_app, webview) = webview();
        let folder = Folder::new("read-refused");
        let path = folder.picture("private.png", b"not for the page");
        let refused = read_bytes(&webview, &path).expect_err("never issued");
        assert_eq!(code(&refused), &json!("notKept"), "{refused}");
    }

    /// The realistic size, as a route that only ever carried a few bytes
    /// proves nothing about a page of handwriting.
    #[test]
    fn ink_read_answers_an_issued_path_with_its_raw_bytes_at_a_realistic_size() {
        let (app, webview) = webview();
        let folder = Folder::new("read-issued");
        let bytes: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        let path = folder.picture("ink-1.png", &bytes);
        issue(&app, &path);
        // A refused save tries again, so a read leaves the picture issued.
        for attempt in ["first", "second"] {
            let got = read_bytes(&webview, &path).expect("an issued path reads");
            // Not `assert_eq!`: a failure would print three million numbers.
            assert!(got == bytes, "the {attempt} read changed the bytes");
        }
    }

    /// Gone is not "never issued": one is the page's mistake, the other is the
    /// person's picture lost, and the page says different things for each.
    #[test]
    fn ink_read_of_an_issued_path_gone_from_disk_has_its_own_code() {
        let (app, webview) = webview();
        let folder = Folder::new("read-gone");
        let path = folder.picture("ink-1.png", b"ink");
        issue(&app, &path);
        std::fs::remove_file(&path).expect("the picture goes");
        let refused = read_bytes(&webview, &path).expect_err("gone from disk");
        assert_eq!(code(&refused), &json!("inkGone"), "{refused}");
    }

    /// The set is what stops the page deleting any file by naming it.
    #[test]
    fn ink_discard_refuses_a_path_not_issued_and_the_file_stays() {
        let (app, webview) = webview();
        let folder = Folder::new("discard-refused");
        let path = folder.picture("private.png", b"not for the page");
        let refused = invoke(&webview, DISCARD, json!({ "path": path })).expect_err("never issued");
        assert_eq!(code(&refused), &json!("notKept"), "{refused}");
        assert!(exists(&path), "a refused delete removed the file");
        // Control: the same path, once issued, does go, so the file above
        // stayed because of the set.
        issue(&app, &path);
        assert_eq!(
            invoke(&webview, DISCARD, json!({ "path": path })),
            Ok(json!(null))
        );
        assert!(!exists(&path));
    }

    #[test]
    fn ink_discard_ends_an_issued_path_once() {
        let (app, webview) = webview();
        let folder = Folder::new("discard-issued");
        let path = folder.picture("ink-1.png", b"ink");
        issue(&app, &path);
        assert_eq!(
            invoke(&webview, DISCARD, json!({ "path": path })),
            Ok(json!(null))
        );
        assert!(!exists(&path));
        assert!(issued(&app.state::<super::KeptInk>()).is_empty());
        let second = invoke(&webview, DISCARD, json!({ "path": path })).expect_err("already ended");
        assert_eq!(code(&second), &json!("notKept"), "{second}");
        let read = read_bytes(&webview, &path).expect_err("already ended");
        assert_eq!(code(&read), &json!("notKept"), "{read}");
    }

    /// Already gone is the end this call asks for, so it cannot be a failure
    /// that leaves the path issued for ever.
    #[test]
    fn ink_discard_of_an_issued_path_gone_from_disk_counts_as_gone() {
        let (app, webview) = webview();
        let folder = Folder::new("discard-gone");
        let path = folder.picture("ink-1.png", b"ink");
        issue(&app, &path);
        std::fs::remove_file(&path).expect("the picture goes");
        assert_eq!(
            invoke(&webview, DISCARD, json!({ "path": path })),
            Ok(json!(null))
        );
        assert!(issued(&app.state::<super::KeptInk>()).is_empty());
    }

    /// Discarding one picture says nothing of another still waiting in a
    /// second box.
    #[test]
    fn discarding_one_picture_leaves_another_readable() {
        let (app, webview) = webview();
        let folder = Folder::new("two-pictures");
        let first = folder.picture("ink-1.png", b"first");
        let second = folder.picture("ink-2.png", b"second");
        issue(&app, &first);
        issue(&app, &second);
        assert_eq!(
            invoke(&webview, DISCARD, json!({ "path": first })),
            Ok(json!(null))
        );
        assert!(!exists(&first));
        assert_eq!(read_bytes(&webview, &second), Ok(b"second".to_vec()));
        assert!(exists(&second));
    }

    /// A directory stands in for a file that cannot be read or deleted: only a
    /// missing file counts as gone, and a delete that failed must say so and
    /// leave the path able to try again.
    #[test]
    fn a_failure_on_an_issued_path_is_not_gone() {
        let (app, webview) = webview();
        let folder = Folder::new("failures");
        let path = folder.0.join("ink-1.png");
        std::fs::create_dir(&path).expect("a directory by the picture's name");
        let path = path.to_str().expect("a UTF-8 path").to_owned();
        issue(&app, &path);
        let read = read_bytes(&webview, &path).expect_err("a directory reads as no bytes");
        assert_eq!(code(&read), &json!("inkUnreadable"), "{read}");
        let discard = invoke(&webview, DISCARD, json!({ "path": path }))
            .expect_err("a directory is not removed as a file");
        assert_eq!(code(&discard), &json!("inkNotRemoved"), "{discard}");
        assert!(exists(&path));
        assert_eq!(issued(&app.state::<super::KeptInk>()), [path]);
    }

    /// A page able to respell an issued path could reach past it; the same
    /// file by another spelling is not the string the pad answered.
    #[test]
    fn another_spelling_of_an_issued_path_is_not_that_path() {
        let (app, webview) = webview();
        let folder = Folder::new("spelling");
        let path = folder.picture("ink-1.png", b"ink");
        issue(&app, &path);
        let respelled = format!("{}/./ink-1.png", folder.0.display());
        assert!(exists(&respelled), "the respelling names the same file");
        let read = read_bytes(&webview, &respelled).expect_err("not the issued string");
        assert_eq!(code(&read), &json!("notKept"), "{read}");
        let discard =
            invoke(&webview, DISCARD, json!({ "path": respelled })).expect_err("not issued");
        assert_eq!(code(&discard), &json!("notKept"), "{discard}");
        assert!(exists(&path));
    }

    /// Off iOS nothing else reads these three: a command missing from any of
    /// them shows only on a device, as a refusal the page cannot explain.
    #[test]
    fn the_new_ink_commands_are_declared_and_granted() {
        let build = include_str!("../build.rs");
        for cmd in ["\"ink_read\"", "\"ink_discard\""] {
            assert!(build.contains(cmd), "{cmd} is not in COMMANDS");
        }
        let capability: Value =
            serde_json::from_str(include_str!("../../../capabilities/ink.json"))
                .expect("the ink capability");
        let granted = capability["permissions"]
            .as_array()
            .expect("the capability's permissions");
        for permission in [
            "hylla-markup:allow-ink-available",
            "hylla-markup:allow-ink-write",
            "hylla-markup:allow-ink-read",
            "hylla-markup:allow-ink-discard",
        ] {
            assert!(
                granted.contains(&json!(permission)),
                "{permission} is not granted"
            );
        }
        // Its description counts the commands the capability grants.
        assert!(
            !include_str!("../permissions/default.toml").contains("two commands"),
            "the default permission's words still count two commands"
        );
    }

    /// What the native side answers is read by one host-testable step, as
    /// the iOS arm of the command is compiled only for a device.
    #[test]
    fn the_native_answer_says_whether_ink_is_available() {
        assert_eq!(
            super::availability(Ok(json!({"available": true}))),
            Ok(true)
        );
        assert_eq!(
            super::availability(Ok(json!({"available": false}))),
            Ok(false)
        );
    }

    /// A native failure is never "not available": the page hears why, by the
    /// same code and words as a refused write, and can show it.
    #[test]
    fn a_native_failure_reaches_the_page_by_its_code_and_words() {
        let failed = super::InkError::Pad {
            code: "noRecognition".to_owned(),
            message: "Vision cannot read handwriting here: no text model.".to_owned(),
        };
        let refused =
            super::availability(Err(failed.clone())).expect_err("a failure is never false");
        assert_eq!(refused, failed);
        assert_eq!(
            tauri::ipc::InvokeError::from(refused).0,
            json!({
                "code": "noRecognition",
                "message": "Vision cannot read handwriting here: no text model.",
            })
        );
    }

    /// An answer that does not say is a defect to report, never "no": the page
    /// would otherwise hide the button with nothing to say why.
    #[test]
    fn a_native_answer_that_does_not_say_is_a_typed_failure() {
        for answer in [
            json!({}),
            json!(null),
            json!({"available": "yes"}),
            json!({"available": 1}),
        ] {
            let refused =
                super::availability(Ok(answer.clone())).expect_err("an unread answer is not false");
            assert_eq!(refused.code(), "badAnswer", "{answer}");
        }
    }

    /// The oracle read against a name the plugin never registered, so a
    /// refusal spelled another way cannot pass the two checks above.
    #[test]
    fn an_unregistered_ink_command_is_refused() {
        let (_app, webview) = webview();
        let absent = invoke(&webview, "plugin:hylla-markup|ink_nothing", json!({}))
            .expect_err("no such command");
        assert!(absent.to_string().contains("not found"), "{absent}");
    }
}
