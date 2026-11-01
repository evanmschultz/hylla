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
//! decide, never the page's.

use std::fmt;
use std::path::Path;

use serde_json::{json, Value};
use tauri::{
    ipc::InvokeError,
    plugin::{Builder, TauriPlugin},
    AppHandle, Runtime,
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
}

impl InkError {
    /// The refusal's name, for the page to branch on.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::NotHere => "notHere",
            Self::NoFolder(_) => "noFolder",
            Self::Pad { code, .. } => code,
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

/// Opens the ink pad full screen, and answers once the person's writing is
/// read: `{ text }`, plus `inkPath`, the kept picture of the ink, when the
/// pad's "Keep handwriting" switch was on at Convert. `keep_ink` is where
/// that switch starts.
///
/// # Errors
/// [`InkError`]: off iOS, a folder that cannot be found, or the pad's own
/// refusal, closing included.
#[tauri::command]
async fn ink_write<R: Runtime>(app: AppHandle<R>, keep_ink: bool) -> Result<Value, InkError> {
    write(&app, keep_ink).await
}

#[cfg(target_os = "ios")]
async fn write<R: Runtime>(app: &AppHandle<R>, keep_ink: bool) -> Result<Value, InkError> {
    use tauri::Manager;
    let viewer = app.try_state::<Viewer<R>>().ok_or(InkError::NotHere)?;
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| InkError::NoFolder(e.to_string()))?
        .join("ink");
    viewer
        .handle
        .run_mobile_plugin_async::<Value>(
            "inkWrite",
            json!({ "keepInk": keep_ink, "saveDir": dir }),
        )
        .await
        .map_err(pad_error)
}

#[cfg(not(target_os = "ios"))]
async fn write<R: Runtime>(_app: &AppHandle<R>, _keep_ink: bool) -> Result<Value, InkError> {
    Err(InkError::NotHere)
}

/// The plugin: on iOS it registers the viewer and manages a [`Viewer`]; on
/// every target it answers the ink commands.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("hylla-markup")
        .invoke_handler(tauri::generate_handler![ink_available, ink_write])
        .setup(|_app, _api| {
            #[cfg(target_os = "ios")]
            {
                use tauri::Manager;
                let handle = _api.register_ios_plugin(init_plugin_hylla_markup)?;
                _app.manage(Viewer { handle });
            }
            Ok(())
        })
        .build()
}

#[cfg(all(test, not(target_os = "ios")))]
mod tests {
    use serde_json::{json, Value};
    use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};

    fn webview() -> (tauri::App<MockRuntime>, tauri::WebviewWindow<MockRuntime>) {
        // The phone's capability files grant these; the mock context carries
        // none. The absent name is granted too, so its refusal is the plugin's.
        let mut context = mock_context(noop_assets());
        for cmd in ["ink_available", "ink_write", "ink_nothing"] {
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
            .map(|body| body.deserialize::<Value>().expect("a JSON answer"))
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
        for keep in [false, true] {
            let refused = invoke(
                &webview,
                "plugin:hylla-markup|ink_write",
                json!({ "keepInk": keep }),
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
