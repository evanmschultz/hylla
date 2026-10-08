//! The phone's markup client against the REAL markup commands. This test
//! builds the shipped composition, serves its webview's IPC on a loopback
//! port, and runs `src/features/kanban/markup/phoneMarkupContract.phone-markup.test.ts`,
//! which holds these commands to the same answers `FakePhoneMarkup` is held to
//! in `phoneMarkupContract.test.ts`. The fake the board's phone specs rest on
//! therefore cannot drift from what the phone does unseen.
//!
//! Apple's viewer is the one part neither side runs: on this host
//! `markup_open` answers that marking up opens on iPhone and iPad. Where the
//! contract needs a copy the viewer saved, `test_viewer_saves` writes it where
//! the viewer writes, into the markup's own copies folder.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::Manager;

use crate::markup::MarkupStore;
use crate::test_home::ScratchHome;

/// Bounds the whole vitest run, so a hung command fails with what it printed.
const SPEC_BOUND: Duration = Duration::from_secs(180);

/// The longest request the bridge reads: the contract's files are a few bytes.
const MAX_REQUEST: usize = 1 << 20;

/// One call the spec makes, as the webview would make it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    cmd: String,
    /// The JSON arguments, absent for a call whose body is raw bytes.
    args: Option<Value>,
    /// A raw body, as the webview sends a `Uint8Array`.
    bytes: Option<Vec<u8>>,
    headers: std::collections::BTreeMap<String, String>,
}

/// Where the viewer writes copies of markup `id`.
fn copies(app: &tauri::AppHandle<MockRuntime>, id: &str) -> Result<PathBuf, String> {
    let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(MarkupStore::new(data.join("markup")).staged(id)?.copies)
}

/// Answers one call: the viewer's save, or a command through the real IPC.
fn answer(webview: &tauri::WebviewWindow<MockRuntime>, call: Call) -> Value {
    if call.cmd == "test_viewer_saves" {
        let args = call.args.unwrap_or(Value::Null);
        let field = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default();
        let bytes: Vec<u8> = args
            .get("bytes")
            .and_then(|b| serde_json::from_value(b.clone()).ok())
            .unwrap_or_default();
        return match copies(webview.app_handle(), field("id")).and_then(|dir| {
            std::fs::write(dir.join(field("name")), bytes).map_err(|e| e.to_string())
        }) {
            Ok(()) => json!({ "ok": null }),
            Err(e) => json!({ "err": e }),
        };
    }
    let mut headers = tauri::http::HeaderMap::new();
    for (name, value) in &call.headers {
        let (Ok(name), Ok(value)) = (
            tauri::http::HeaderName::from_bytes(name.as_bytes()),
            tauri::http::HeaderValue::from_str(value),
        ) else {
            return json!({ "err": format!("the header {name} cannot be sent") });
        };
        headers.insert(name, value);
    }
    let body = match call.bytes {
        Some(bytes) => tauri::ipc::InvokeBody::Raw(bytes),
        None => tauri::ipc::InvokeBody::Json(call.args.unwrap_or(json!({}))),
    };
    let request = tauri::webview::InvokeRequest {
        cmd: call.cmd,
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: "tauri://localhost".parse().expect("mock ipc url"),
        body,
        headers,
        invoke_key: tauri::test::INVOKE_KEY.to_string(),
    };
    match tauri::test::get_ipc_response(webview, request) {
        Ok(tauri::ipc::InvokeResponseBody::Json(text)) => {
            json!({ "ok": serde_json::from_str::<Value>(&text).unwrap_or(Value::Null) })
        }
        Ok(tauri::ipc::InvokeResponseBody::Raw(bytes)) => json!({ "bytes": bytes }),
        Err(e) => json!({ "err": e }),
    }
}

/// Reads one HTTP request's body: the spec posts each call as JSON.
fn read_request(stream: &TcpStream) -> Result<Vec<u8>, String> {
    let mut reader = BufReader::new(stream);
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|e| e.to_string())?;
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().map_err(|_| "a bad length")?;
            }
        }
    }
    if length > MAX_REQUEST {
        return Err(format!("a {length} byte call"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok(body)
}

fn serve(listener: &TcpListener, webview: &tauri::WebviewWindow<MockRuntime>) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { return };
        let said = read_request(&stream)
            .and_then(|body| serde_json::from_slice::<Call>(&body).map_err(|e| e.to_string()))
            .map_or_else(|e| json!({ "err": e }), |call| answer(webview, call))
            .to_string();
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}",
            said.len()
        );
        // The spec reads every reply it waits on; one it abandoned has no reader.
        let _ = stream.write_all(reply.as_bytes());
    }
}

fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../app")
        .canonicalize()
        .expect("the app folder sits beside mobile/")
}

/// Runs the gated spec against `bridge`; whether it passed and what it printed.
fn spec(bridge: &str) -> (bool, String) {
    let app = app_dir();
    let vitest = app.join("node_modules/.bin/vitest");
    assert!(
        vitest.is_file(),
        "{} is missing: this tier runs the phone's TypeScript markup client, so run \
         `pnpm install --frozen-lockfile` in app/ first",
        vitest.display()
    );
    let log = std::env::temp_dir().join(format!(
        "hylla-mobile-markup-contract-{}.log",
        std::process::id()
    ));
    let file = std::fs::File::create(&log).expect("a log file");
    let mut child = Command::new(&vitest)
        .args([
            "run",
            "src/features/kanban/markup/phoneMarkupContract.phone-markup.test.ts",
            "--allowOnly=false",
            "--pool=forks",
            "--maxWorkers=1",
        ])
        .current_dir(&app)
        .env("HYLLA_PHONE_MARKUP_BRIDGE", bridge)
        // Plain text, so the pass count below is read rather than colour codes.
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(file.try_clone().expect("the log, for stdout"))
        .stderr(file)
        .spawn()
        .expect("vitest starts");
    let until = Instant::now() + SPEC_BOUND;
    let status = loop {
        if let Some(status) = child.try_wait().expect("vitest's status") {
            break Some(status);
        }
        if Instant::now() >= until {
            // Killed so the test ends; the log still says how far it got.
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let printed = std::fs::read_to_string(&log).expect("the vitest log");
    // A log of this run alone; the next run makes its own.
    let _ = std::fs::remove_file(&log);
    (status.is_some_and(|s| s.success()), printed)
}

#[test]
fn the_phone_markup_client_gets_from_the_real_commands_what_the_fake_answers() {
    let _home = ScratchHome::new("markup-contract");
    let mut context = mock_context(noop_assets());
    context.config_mut().identifier = "io.hylla.mobile.markup-contract".into();
    let app = crate::shipped(mock_builder(), context).expect("mock app");
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("mock webview");

    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let at = listener.local_addr().expect("the bridge address");
    let serving = webview.clone();
    std::thread::spawn(move || serve(&listener, &serving));

    let (passed, printed) = spec(&format!("http://{at}"));
    assert!(passed, "the phone-markup spec failed:\n{printed}");
    // A run that selected nothing exits 0 too; only a counted pass is one.
    assert!(
        printed.contains("Tests  1 passed (1)"),
        "the phone-markup spec did not run exactly one passing test:\n{printed}"
    );
}
