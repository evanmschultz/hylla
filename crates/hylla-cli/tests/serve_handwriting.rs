//! The handwriting start state over the real `hylla serve`: seeding is a
//! startup property of the one settings path every CLI host takes, and an
//! edit made over MCP waits for the person like every settings change, so only
//! a started process and the app's own answer runner can show either.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};

use hylla_fe_api::CardDecision;
use hylla_fe_api::card_answer::CardAnswerError;
use serde_json::{Value, json};

mod common;
mod settings_approval;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: i64,
}

impl Serve {
    fn spawn(data_dir: &Path) -> Self {
        let mut child = settings_rows::hylla(data_dir)
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        let mut serve = Self {
            child,
            stdin,
            io,
            next_id: 1,
        };
        serve.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "handwriting", "version": "0.1.0"},
            }),
        );
        send_line(
            serve.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        serve
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        send_line(
            self.stdin.as_mut().expect("stdin"),
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        );
        loop {
            let msg = self.io.recv_response(&mut self.child, response_ceiling());
            if msg.get("id") == Some(&json!(id)) {
                return msg;
            }
        }
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> Value {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    /// What `hylla_settings_handwriting_get` says is declared.
    fn declared(&mut self) -> Value {
        let got = self.call("hylla_settings_handwriting_get", &json!({}));
        got["result"]["structuredContent"].clone()
    }

    fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        self.io.join();
    }
}

struct Root {
    _dir: tempfile::TempDir,
    data: PathBuf,
}

/// A fresh data root whose phone sink hears the approval's question.
fn root(notify_base: &str) -> Root {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("state");
    std::fs::create_dir_all(&data).expect("data dir");
    settings_rows::settings_set(
        &data,
        "notify",
        &json!({"enabled": true, "kind": "ntfy", "url": format!("{notify_base}/handwriting"),
                "timeout_ms": 5000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    Root { _dir: dir, data }
}

fn off() -> Value {
    json!({"found": true, "handwriting": {"keep_ink": false}})
}

/// No other process has opened this root, as `hylla settings set` would, and
/// any open by that path may seed: only this serve can have written the row.
#[test]
fn a_fresh_serve_declares_the_handwriting_start_state_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("state");
    std::fs::create_dir_all(&data).expect("data dir");
    let before: Vec<_> = std::fs::read_dir(&data)
        .expect("read data dir")
        .collect::<Result<_, _>>()
        .expect("read entries");
    assert!(before.is_empty(), "the root is untouched: {before:?}");
    let mut serve = Serve::spawn(&data);
    let declared = serve.declared();
    serve.finish();
    assert_eq!(declared, off());
}

/// One MCP round trip whose start the seed provides: nothing changes before
/// the person's yes, the yes applies it, and a later open never seeds over it.
/// The person then changes it back, so a yes applied again would show: with
/// the same value twice, a replay would look like nothing happened.
#[tokio::test(flavor = "multi_thread")]
async fn an_approved_keep_ink_change_applies_once_and_survives_the_next_open() {
    let (sink, _pushes) =
        hylla_test_support::fixture_server::spawn_recording_fixture_server(200, Vec::new());
    let root = root(&sink);
    let mut serve = Serve::spawn(&root.data);
    assert_eq!(serve.declared(), off());

    let asked = serve.call("hylla_settings_handwriting_set", &json!({"keep_ink": true}));
    assert_eq!(serve.declared(), off(), "nothing changes before the yes");
    let request = settings_approval::waiting(&asked);

    let returned = settings_approval::approve_async(&root.data, &asked).await;
    assert_eq!(
        returned,
        json!({"handwriting": {"keep_ink": true}}),
        "what the call says it did"
    );
    let on = json!({"found": true, "handwriting": {"keep_ink": true}});
    assert_eq!(serve.declared(), on, "the yes applies it");
    serve.finish();

    let mut again = Serve::spawn(&root.data);
    let reopened = again.declared();
    again.finish();
    assert_eq!(reopened, on, "a later open keeps the person's choice");

    let path = camino::Utf8PathBuf::from_path_buf(root.data.join("settings.db")).expect("utf8");
    let settings = hylla_settings::SettingsDb::open(&path)
        .await
        .expect("open settings.db");
    settings
        .handwriting_set(&hylla_settings::Handwriting { keep_ink: false })
        .await
        .expect("the person's later change");
    let resent = settings_approval::decide(&root.data, &request, CardDecision::Approve, "").await;
    assert!(
        matches!(resent, Err(CardAnswerError::AlreadyAnswered { .. })),
        "{resent:?}"
    );
    let kept = settings
        .handwriting()
        .await
        .expect("read input.handwriting")
        .expect("declared");
    assert!(!kept.keep_ink, "a resent yes never undoes a later change");
}
