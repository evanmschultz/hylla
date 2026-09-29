//! The phone's page zoom. Tauri registers its own webview zoom command on
//! desktop only, while the WKWebView under the phone app has page zoom too
//! (iOS 14 and later), so the shell exposes it itself.

use std::fmt;

use serde::{Serialize, Serializer};
use tauri::{Runtime, Webview};

/// Why a zoom was not applied. Sent to the webview as its plain message, which
/// the app shows as it is.
#[derive(Debug, Clone, PartialEq)]
pub enum ZoomError {
    /// Not a positive, finite factor: no webview can take it.
    Invalid(f64),
    /// The webview refused it.
    Refused(String),
}

impl fmt::Display for ZoomError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(value) => write!(f, "{value} is not a zoom level"),
            Self::Refused(reason) => write!(f, "the phone refused the zoom: {reason}"),
        }
    }
}

impl std::error::Error for ZoomError {}

impl Serialize for ZoomError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Zooms the calling webview's page, as the app's zoom setting asks. The
/// range is the app's to decide; this refuses only what is not a zoom at all.
#[tauri::command]
pub fn phone_set_zoom<R: Runtime>(webview: Webview<R>, value: f64) -> Result<(), ZoomError> {
    if !(value.is_finite() && value > 0.0) {
        return Err(ZoomError::Invalid(value));
    }
    webview
        .set_zoom(value)
        .map_err(|e| ZoomError::Refused(e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};
    use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};

    fn call(webview: &tauri::WebviewWindow<MockRuntime>, body: Value) -> Result<Value, Value> {
        let request = tauri::webview::InvokeRequest {
            cmd: "phone_set_zoom".into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().expect("mock ipc url"),
            body: tauri::ipc::InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        tauri::test::get_ipc_response(webview, request)
            .map(|b| b.deserialize::<Value>().expect("json reply"))
    }

    fn webview() -> tauri::WebviewWindow<MockRuntime> {
        let app = mock_builder()
            .invoke_handler(tauri::generate_handler![super::phone_set_zoom])
            .build(mock_context(noop_assets()))
            .expect("mock app");
        tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("mock webview")
    }

    /// The argument name is the webview's contract: `{ value }`, as the app sends it.
    #[test]
    fn a_zoom_the_app_sends_is_applied() {
        assert_eq!(call(&webview(), json!({ "value": 1.5 })), Ok(Value::Null));
    }

    /// Refused in words the app can show as they are, never an object.
    #[test]
    fn a_factor_that_is_no_zoom_is_refused_by_name() {
        let webview = webview();
        for bad in [json!(0.0), json!(-1.0)] {
            let answer = call(&webview, json!({ "value": bad }));
            assert_eq!(
                answer,
                Err(Value::String(format!(
                    "{} is not a zoom level",
                    bad.as_f64().unwrap()
                ))),
            );
        }
    }
}
