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
#[tauri::command]
async fn ink_available<R: Runtime>(app: AppHandle<R>) -> bool {
    available(&app).await
}

#[cfg(target_os = "ios")]
async fn available<R: Runtime>(app: &AppHandle<R>) -> bool {
    use tauri::Manager;
    let Some(viewer) = app.try_state::<Viewer<R>>() else {
        return false;
    };
    let answer: Result<Value, _> = viewer
        .handle
        .run_mobile_plugin_async("inkAvailable", json!({}))
        .await;
    // A pad that cannot say whether it works does not work: the page offers
    // no button it would then have to refuse.
    matches!(answer, Ok(v) if v.get("available") == Some(&Value::Bool(true)))
}

#[cfg(not(target_os = "ios"))]
async fn available<R: Runtime>(_app: &AppHandle<R>) -> bool {
    false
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
        .map_err(|e| match e {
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
        })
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
        let app = mock_builder()
            .plugin(super::init())
            .build(mock_context(noop_assets()))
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
