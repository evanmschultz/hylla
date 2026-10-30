//! This install's Apple push registration, for the webview to hand the desktop over the link
//! (`phone_push_register`): the device token, the push host it belongs to, and this build's
//! bundle id, which a push to the token must name (the development build and the TestFlight build
//! differ). The desktop keeps it for this phone and is the one that checks it; nothing here
//! second-guesses the token.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Runtime};

/// The push host a token belongs to, by the names the desktop stores
/// (`ApnsEnvironment` in `crates/hylla-settings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushEnvironment {
    Sandbox,
    Production,
}

/// Exactly the arguments `phone_push_register` takes on the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PushRegistration {
    pub token: String,
    pub environment: PushEnvironment,
    /// This build's bundle id: the APNs topic its tokens belong to.
    pub topic: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    Native(hylla_push::Error),
    /// The native side named a push host this build does not know.
    Environment(String),
}

impl std::fmt::Display for PushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native(e) => write!(f, "{e}"),
            Self::Environment(named) => write!(
                f,
                "the phone named an Apple push host this app does not know: {named:?}"
            ),
        }
    }
}

impl std::error::Error for PushError {}

impl PushError {
    /// What the webview may act on: `denied` is the person's own choice, not a fault.
    fn kind(&self) -> &'static str {
        match self {
            Self::Native(hylla_push::Error::Unsupported) => "unsupported",
            Self::Native(hylla_push::Error::Refused { code, .. })
                if code.as_deref() == Some("denied") =>
            {
                "denied"
            }
            Self::Native(hylla_push::Error::Refused { .. }) => "refused",
            Self::Native(hylla_push::Error::NotStarted | hylla_push::Error::Unreadable(_))
            | Self::Environment(_) => "unreadable",
        }
    }
}

/// `{kind, message}`, as every other phone command's refusal.
impl Serialize for PushError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut out = s.serialize_struct("PushError", 2)?;
        out.serialize_field("kind", self.kind())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}

/// The native answer in the form the desktop takes, for the build whose bundle id is `topic`.
///
/// # Errors
/// [`PushError::Environment`] for a host name that is neither `sandbox` nor `production`.
pub fn registration(
    native: hylla_push::Registered,
    topic: &str,
) -> Result<PushRegistration, PushError> {
    let environment = match native.environment.as_str() {
        "sandbox" => PushEnvironment::Sandbox,
        "production" => PushEnvironment::Production,
        _ => return Err(PushError::Environment(native.environment)),
    };
    Ok(PushRegistration {
        token: native.token,
        environment,
        topic: topic.to_owned(),
    })
}

/// Registers this install with Apple and returns what the desktop needs to push to it. The
/// first call asks the person whether Hylla may show notifications. The topic is this build's
/// identifier, which Tauri builds the app's bundle id from, so the development build names its
/// own and the TestFlight build its own.
#[tauri::command]
pub async fn push_device_token<R: Runtime>(
    app: AppHandle<R>,
) -> Result<PushRegistration, PushError> {
    let native = hylla_push::register(&app)
        .await
        .map_err(PushError::Native)?;
    registration(native, &app.config().identifier)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn native(environment: &str) -> hylla_push::Registered {
        hylla_push::Registered {
            token: TOKEN.into(),
            environment: environment.into(),
        }
    }

    /// The desktop arm reads these exact keys and names; `cmd_push.rs` in `app/src-tauri` pins
    /// the same JSON from its side.
    #[test]
    fn a_registration_is_the_desktops_arguments_word_for_word() {
        assert_eq!(
            [
                serde_json::to_value(
                    registration(native("sandbox"), "io.hylla.mobile.dev").expect("sandbox")
                ),
                serde_json::to_value(
                    registration(native("production"), "io.hylla.mobile").expect("production")
                ),
            ]
            .map(|v| v.expect("serializes")),
            [
                json!({"token": TOKEN, "environment": "sandbox", "topic": "io.hylla.mobile.dev"}),
                json!({"token": TOKEN, "environment": "production", "topic": "io.hylla.mobile"}),
            ]
        );
    }

    /// Each build names its own bundle id: the shipped configuration and the development overlay
    /// declare different identifiers, and the topic follows whichever the build was made from.
    #[test]
    fn the_topic_is_the_identifier_each_build_is_made_from() {
        let read = |file: &str| -> serde_json::Value {
            let path = std::path::Path::new(
                &std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package"),
            )
            .join(file);
            serde_json::from_str(&std::fs::read_to_string(&path).expect("config"))
                .expect("json config")
        };
        let ids = [
            read("tauri.conf.json")["identifier"].clone(),
            read("tauri.dev.conf.json")["identifier"].clone(),
        ];
        assert_eq!(
            ids,
            [json!("io.hylla.mobile"), json!("io.hylla.mobile.dev")],
            "the two builds' bundle ids"
        );
        let app = tauri::test::mock_app();
        assert_eq!(
            registration(native("sandbox"), &app.config().identifier)
                .expect("sandbox")
                .topic,
            app.config().identifier
        );
    }

    /// A host this build cannot name is refused, never guessed: a token sent to the wrong host
    /// is refused by Apple as a bad token and then forgotten by the desktop.
    #[test]
    fn an_unknown_push_host_is_refused_by_name() {
        let refused = registration(native("development"), "io.hylla.mobile").expect_err("refused");
        assert_eq!(
            serde_json::to_value(&refused).expect("serializes"),
            json!({"kind": "unreadable", "message": refused.to_string()})
        );
        assert!(refused.to_string().contains("\"development\""), "{refused}");
    }

    /// The webview stays quiet only for the person's own no; every other refusal is a fault
    /// it reports.
    #[test]
    fn only_the_persons_no_reads_as_denied() {
        let refused = |code: Option<&str>| {
            PushError::Native(hylla_push::Error::Refused {
                code: code.map(str::to_owned),
                message: "no".into(),
            })
            .kind()
        };
        assert_eq!(
            [
                refused(Some("denied")),
                refused(Some("apple")),
                refused(None),
                PushError::Native(hylla_push::Error::Unsupported).kind(),
            ],
            ["denied", "refused", "refused", "unsupported"]
        );
    }

    /// Off an iPhone the command answers, by name, rather than waiting on a native side that
    /// is not there.
    #[test]
    fn off_an_iphone_registering_is_refused_by_name() {
        let app = tauri::test::mock_app();
        let refused = tauri::async_runtime::block_on(push_device_token(app.handle().clone()))
            .expect_err("refused");
        assert_eq!(refused, PushError::Native(hylla_push::Error::Unsupported));
    }
}
