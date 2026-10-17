//! A full-screen markup screen for a file from a card, opening straight into
//! drawing with Apple's PencilKit tools (DL-577, DL-585, DL-664). Each marked
//! copy the person saves is written into a
//! folder the caller names; the file opened is never written.
//!
//! The app reaches the viewer through [`Viewer`] alone: the plugin grants the
//! webview no command, so what is opened and where its copies go is always
//! the app's own markup store's to decide.

use std::path::Path;

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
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

/// The plugin: on iOS it registers the viewer and manages a [`Viewer`].
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("hylla-markup")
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
