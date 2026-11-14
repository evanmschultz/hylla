//! A paired phone registering for Apple push: its device token, the push host it belongs to, and
//! the bundle id of the app holding it (a development build and a TestFlight build differ, and a
//! push must name the one the token belongs to), kept in `settings.db` under the phone's own
//! enrolled id. The id is the connection's, never one the phone names, so a phone only ever
//! registers itself.

use hylla_settings::ApnsEnvironment;
use serde_json::Value;
use tauri::{AppHandle, Manager, Runtime};

use super::{Args, Reply, Table};
use crate::hylla::HyllaState;

/// The one command; its arguments are `{token, environment, topic}`. A phone built before it
/// sent `topic` omits it and is pushed under the declared topic.
pub(super) const REGISTER: &str = "phone_push_register";
/// Names the shape a refused registration broke, never the value: a wrong paste may be
/// something else.
const MALFORMED: &str = "phone_push_register takes {token, environment, topic}; environment is \
     sandbox or production, topic is the app's bundle id";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    token: String,
    environment: ApnsEnvironment,
    #[serde(default)]
    topic: Option<String>,
}

pub(super) fn register<R: Runtime>(table: &mut Table, app: &AppHandle<R>) {
    let app = app.clone();
    table.add(REGISTER, move |args: Args, out| {
        let app = app.clone();
        async move {
            let Args::Json(args) = args else {
                return Err(format!("{REGISTER} takes JSON arguments"));
            };
            let wanted: Registration =
                serde_json::from_value(Value::Object(args)).map_err(|_| MALFORMED.to_owned())?;
            let device = out
                .device
                .ok_or_else(|| "this phone is no longer paired with this desktop".to_owned())?;
            let state = app.try_state::<HyllaState>().ok_or_else(|| {
                "the Hylla settings store is not running on this desktop".to_owned()
            })?;
            state
                .settings()
                .apns_device_set(
                    &device,
                    &wanted.token,
                    wanted.environment,
                    wanted.topic.as_deref(),
                )
                .await
                .map_err(|e| e.to_string())?;
            Ok(Reply::Json(Value::Null))
        }
    });
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use hylla_settings::{ApnsDevice, ApnsEnvironment, SettingsDb};
    use serde_json::{json, Value};
    use tauri::Manager;

    use super::super::frames::{DesktopFrame, PhoneFrame};
    use crate::hylla::{self, HyllaState};
    use crate::modules::remote::testing::{self, Served};

    const TOKEN: &str = "A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C6D7E8F90";
    const OTHER_TOKEN: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    /// The shipped phone link with the whole app allowed, served as settings serve it.
    async fn served(
        app: &tauri::AppHandle<tauri::test::MockRuntime>,
        dir: &std::path::Path,
    ) -> Served {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port();
        let link = hylla_settings::PhoneLink {
            enabled: true,
            listen: Some(format!("127.0.0.1:{port}")),
            commands: hylla_settings::shipped_full_app_commands().expect("the list parses"),
            ..hylla_settings::shipped_phone_link().expect("the seed parses")
        };
        let declared =
            crate::phone_link::cascade(&link, camino::Utf8Path::from_path(dir).expect("utf-8"))
                .expect("a valid row");
        testing::serve(&declared, app)
            .await
            .expect("the server starts")
            .expect("the link is on")
    }

    /// A paired phone on the real sealed link, and the id this desktop enrolled it under.
    async fn phone(server: &Served) -> (testing::Phone, String) {
        let phone = testing::Phone::pair(server, super::super::PATH).await;
        let id = server
            .on_disk()
            .devices()
            .iter()
            .find(|d| d.public == *phone.key.public())
            .map(|d| d.id.clone())
            .expect("the phone is enrolled");
        (phone, id)
    }

    async fn call(ws: &mut testing::Phone, id: u32, args: Value) -> Result<Value, String> {
        let Value::Object(args) = args else {
            panic!("args are a JSON object")
        };
        let frame = PhoneFrame::Call {
            id,
            cmd: super::REGISTER.to_owned(),
            args,
        };
        ws.send(&frame.encode().expect("the CALL encodes")).await;
        let answer = tokio::time::timeout(Duration::from_secs(60), ws.recv())
            .await
            .expect("an answer in time")
            .expect("a binary answer");
        match DesktopFrame::decode(&answer).expect("a desktop frame") {
            DesktopFrame::OkJson { id: got, value } if got == id => Ok(value),
            DesktopFrame::Error { id: got, message } if got == id => Err(message),
            other => panic!("call {id}: unexpected answer {other:?}"),
        }
    }

    async fn registered(db: &SettingsDb) -> Vec<ApnsDevice> {
        db.apns_devices().await.expect("the tokens read")
    }

    const OTHER_TOPIC: &str = "io.hylla.mobile.test";
    const TESTFLIGHT_TOPIC: &str = "io.hylla.mobile";

    /// Exactly what the phone's `push_device_token` hands the webview to send
    /// (`mobile/src-tauri/src/push.rs` pins the same JSON from its side).
    fn sent(token: &str, environment: &str, topic: &str) -> Value {
        json!({"token": token, "environment": environment, "topic": topic})
    }

    /// Each phone's registration lands under the id this desktop enrolled IT under, whatever
    /// the phone says: two phones never overwrite each other, and a second registration from
    /// one phone replaces its own token, environment, topic and all.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn each_paired_phone_registers_its_own_token_over_the_link() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let db = app.state::<HyllaState>().settings().clone();
        let server = served(app.handle(), root.path()).await;
        let (mut a, a_id) = phone(&server).await;
        let (mut b, b_id) = phone(&server).await;

        let first = call(&mut a, 1, sent(TOKEN, "sandbox", OTHER_TOPIC)).await;
        let other = call(&mut b, 1, sent(OTHER_TOKEN, "production", TESTFLIGHT_TOPIC)).await;
        let after_both = registered(&db).await;
        let again = call(&mut a, 2, sent(OTHER_TOKEN, "production", TESTFLIGHT_TOPIC)).await;

        let mut want = vec![
            ApnsDevice {
                device_id: a_id.clone(),
                token: OTHER_TOKEN.to_owned(),
                environment: ApnsEnvironment::Production,
                topic: Some(TESTFLIGHT_TOPIC.to_owned()),
            },
            ApnsDevice {
                device_id: b_id.clone(),
                token: OTHER_TOKEN.to_owned(),
                environment: ApnsEnvironment::Production,
                topic: Some(TESTFLIGHT_TOPIC.to_owned()),
            },
        ];
        want.sort_by(|x, y| x.device_id.cmp(&y.device_id));
        let mut want_both = vec![
            ApnsDevice {
                device_id: a_id,
                token: TOKEN.to_ascii_lowercase(),
                environment: ApnsEnvironment::Sandbox,
                topic: Some(OTHER_TOPIC.to_owned()),
            },
            want.iter()
                .find(|d| d.device_id == b_id)
                .expect("b")
                .clone(),
        ];
        want_both.sort_by(|x, y| x.device_id.cmp(&y.device_id));
        assert_eq!(
            (first, other, after_both, again, registered(&db).await),
            (
                Ok(Value::Null),
                Ok(Value::Null),
                want_both,
                Ok(Value::Null),
                want
            )
        );
    }

    /// A malformed registration is refused before anything is written, and the refusal never
    /// carries back what was sent: a wrong paste may be something else.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_malformed_registration_writes_nothing_and_echoes_nothing() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let db = app.state::<HyllaState>().settings().clone();
        let server = served(app.handle(), root.path()).await;
        let (mut ws, _) = phone(&server).await;
        let secretish = "not-a-token-but-a-secret-value-pasted-by-mistake";

        let mut refused = Vec::new();
        for (id, args) in (1..).zip([
            sent(secretish, "sandbox", OTHER_TOPIC),
            sent(TOKEN, "development", OTHER_TOPIC),
            sent(TOKEN, "sandbox", &format!("{secretish}/pasted")),
            sent(TOKEN, "sandbox", "io.hylla\r\napns-priority: 5"),
            json!({"token": TOKEN}),
            json!({"token": TOKEN, "environment": "sandbox", "device": "someone-else"}),
        ]) {
            refused.push(call(&mut ws, id, args).await);
        }

        for answer in &refused {
            let Err(message) = answer else {
                panic!("a malformed registration was accepted: {refused:?}")
            };
            assert!(!message.contains(secretish), "{message}");
        }
        assert_eq!(registered(&db).await, Vec::new());
        // Control: the same phone's well-formed registration is taken.
        assert_eq!(
            call(&mut ws, 9, sent(TOKEN, "sandbox", OTHER_TOPIC)).await,
            Ok(Value::Null)
        );
        assert_eq!(registered(&db).await.len(), 1);
    }

    /// A phone built before it sent its topic still registers; it is pushed under the declared
    /// topic.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_registration_without_a_topic_is_kept_naming_none() {
        let _fresh = testing::fresh();
        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_app();
        let (state, _storage) = hylla::test_state(root.path()).await;
        app.manage(state);
        let db = app.state::<HyllaState>().settings().clone();
        let server = served(app.handle(), root.path()).await;
        let (mut ws, id) = phone(&server).await;

        assert_eq!(
            call(
                &mut ws,
                1,
                json!({"token": TOKEN, "environment": "production"})
            )
            .await,
            Ok(Value::Null)
        );
        assert_eq!(
            registered(&db).await,
            vec![ApnsDevice {
                device_id: id,
                token: TOKEN.to_ascii_lowercase(),
                environment: ApnsEnvironment::Production,
                topic: None,
            }]
        );
    }
}
