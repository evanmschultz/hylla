//! Apple push on the phone, native half: the Swift plugin under `ios/` asks the person once,
//! registers this install with Apple, and hears a tapped push. Everything it hands over is
//! passed on as it came; the app decides what a token or a tapped link means.
//!
//! Off iOS there is no native side: registering is refused by name and taps never come.

use tauri::plugin::{Builder, TauriPlugin};
use tauri::{AppHandle, Runtime};

/// What iOS handed over for this install.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct Registered {
    /// The device token, as the Swift side wrote it out: lowercase hex.
    pub token: String,
    /// The Apple push host the token belongs to, read from this build's signing: `sandbox` or
    /// `production`.
    pub environment: String,
}

/// Why registering did not give a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// This build has no native side to ask.
    Unsupported,
    /// The plugin was never set up on this app.
    NotStarted,
    /// The Swift side refused: the person said no, Apple refused this build, or the build
    /// carries no push entitlement. `code` is the Swift side's own name for which.
    Refused {
        code: Option<String>,
        message: String,
    },
    /// The Swift side answered with something that is not a registration.
    Unreadable(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("Apple push registers only on an iPhone"),
            Self::NotStarted => f.write_str("the push plugin is not set up in this app"),
            Self::Refused { message, .. } => f.write_str(message),
            Self::Unreadable(e) => {
                write!(f, "the phone's push registration could not be read: {e}")
            }
        }
    }
}

impl std::error::Error for Error {}

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_hylla_push);

/// The registered Swift plugin; managed only where there is one.
#[cfg(target_os = "ios")]
struct Native<R: Runtime>(tauri::plugin::PluginHandle<R>);

/// One tapped push, as the Swift side sends it.
#[cfg(target_os = "ios")]
#[derive(serde::Deserialize)]
struct Tap {
    link: String,
}

/// Where the Swift side sends taps; it holds any that came before this arrived.
#[cfg(target_os = "ios")]
#[derive(serde::Serialize)]
struct TapHandler {
    handler: tauri::ipc::Channel,
}

/// The plugin. `on_tap` gets the link a tapped push carried, exactly as sent; a push sent
/// without one opens the app and reaches nothing here.
pub fn init<R: Runtime>(on_tap: fn(&AppHandle<R>, &str)) -> TauriPlugin<R> {
    Builder::new("hylla-push")
        .setup(move |app, api| {
            #[cfg(target_os = "ios")]
            {
                use tauri::Manager;
                let handle = api.register_ios_plugin(init_plugin_hylla_push)?;
                let tapped = app.clone();
                let handler = tauri::ipc::Channel::new(move |body| {
                    let tap: Tap = body.deserialize()?;
                    on_tap(&tapped, &tap.link);
                    Ok(())
                });
                handle.run_mobile_plugin::<()>("setTapHandler", TapHandler { handler })?;
                app.manage(Native(handle));
            }
            #[cfg(not(target_os = "ios"))]
            let _ = (app, api, on_tap);
            Ok(())
        })
        .build()
}

/// Asks iOS for this install's device token: the first time, the person is asked whether
/// Hylla may show notifications. Waits for Apple's answer.
///
/// # Errors
/// [`Error::Unsupported`] off iOS; [`Error::Refused`] when the person or Apple said no.
pub async fn register<R: Runtime>(app: &AppHandle<R>) -> Result<Registered, Error> {
    #[cfg(target_os = "ios")]
    {
        use tauri::plugin::mobile::PluginInvokeError;
        use tauri::Manager;
        let native = app.try_state::<Native<R>>().ok_or(Error::NotStarted)?;
        native
            .0
            .run_mobile_plugin_async::<Registered>("registerDevice", ())
            .await
            .map_err(|e| match e {
                PluginInvokeError::InvokeRejected(r) => Error::Refused {
                    code: r.code,
                    message: r
                        .message
                        .unwrap_or_else(|| "the phone refused to register".into()),
                },
                other => Error::Unreadable(other.to_string()),
            })
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = app;
        Err(Error::Unsupported)
    }
}
