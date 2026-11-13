//! The phone's markup client against the REAL markup commands. This test
//! builds the shipped composition, serves its webview's IPC on a loopback
//! port, and runs `src/features/kanban/markup/phoneMarkupContract.phone-markup.test.ts`,
//! which holds these commands to the same answers `FakePhoneMarkup` is held to
//! in `phoneMarkupContract.test.ts`. The fake the board's phone specs rest on
//! therefore cannot drift from what the phone does unseen.
//!
//! Apple's viewer is the one part neither side runs. In its place this test
//! gives the real `markup_open` a [`HostViewer`] that stays open until the
//! spec closes it, so the lock, the refusal while a file is open and what a
//! relaunch offers meanwhile are the real command's. While it is open,
//! `test_viewer_saves` writes a copy where the viewer writes, into the
//! markup's own copies folder.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::Manager;

use crate::markup::{HostViewer, MarkupStore};
use crate::tests::ScratchHome;

/// How long the spec may wait for the viewer to be shown.
const SHOWN_BOUND: Duration = Duration::from_secs(30);

/// The viewer standing in for Apple's: shown when `markup_open` calls it,
/// closed when the spec says the person closed it.
#[derive(Clone, Default)]
struct Viewer {
    shown: Arc<AtomicBool>,
    /// Set when the person closes the viewer; the open call clears it.
    closed: Arc<(Mutex<bool>, Condvar)>,
}

impl Viewer {
    fn host(&self) -> HostViewer {
        let viewer = self.clone();
        HostViewer(Box::new(move |_file, _copies| {
            let viewer = viewer.clone();
            Box::pin(async move {
                viewer.shown.store(true, Ordering::SeqCst);
                let closed = viewer.closed.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let (flag, wake) = &*closed;
                    let mut flag = flag.lock().unwrap_or_else(PoisonError::into_inner);
                    while !*flag {
                        flag = wake.wait(flag).unwrap_or_else(PoisonError::into_inner);
                    }
                    *flag = false;
                })
                .await
                .map_err(|e| e.to_string())?;
                viewer.shown.store(false, Ordering::SeqCst);
                Ok(())
            })
        }))
    }

    /// The person closes the viewer.
    fn close(&self) {
        let (flag, wake) = &*self.closed;
        *flag.lock().unwrap_or_else(PoisonError::into_inner) = true;
        wake.notify_all();
    }

    /// Waits until the viewer is showing a file.
    fn wait_shown(&self) -> Result<(), String> {
        let until = Instant::now() + SHOWN_BOUND;
        while !self.shown.load(Ordering::SeqCst) {
            if Instant::now() >= until {
                return Err("the viewer was never shown".to_owned());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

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

/// Answers one call: what the person does in the viewer, or a command
/// through the real IPC.
fn answer(webview: &tauri::WebviewWindow<MockRuntime>, viewer: &Viewer, call: Call) -> Value {
    if call.cmd == "test_viewer_shown" {
        return match viewer.wait_shown() {
            Ok(()) => json!({ "ok": null }),
            Err(e) => json!({ "err": e }),
        };
    }
    if call.cmd == "test_viewer_closes" {
        viewer.close();
        return json!({ "ok": null });
    }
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

/// Each call on its own thread: `markup_open` answers only once the viewer
/// closes, and the calls made meanwhile must still be answered.
fn serve(listener: &TcpListener, webview: &tauri::WebviewWindow<MockRuntime>, viewer: &Viewer) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { return };
        let (webview, viewer) = (webview.clone(), viewer.clone());
        std::thread::spawn(move || {
            let said = read_request(&stream)
                .and_then(|body| serde_json::from_slice::<Call>(&body).map_err(|e| e.to_string()))
                .map_or_else(
                    |e| json!({ "err": e }),
                    |call| answer(&webview, &viewer, call),
                )
                .to_string();
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{said}",
                said.len()
            );
            // The spec reads every reply it waits on; one it abandoned has no reader.
            let _ = stream.write_all(reply.as_bytes());
        });
    }
}

fn app_dir() -> PathBuf {
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package"))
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
            "--project",
            "phone-markup",
            "--allowOnly=false",
            // No worker count: the project runs its files one at a time by its
            // own `fileParallelism: false`; a `--maxWorkers` loses to its config.
            "--pool=forks",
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
    let viewer = Viewer::default();
    assert!(app.manage(viewer.host()), "no other viewer is managed");
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("mock webview");

    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let at = listener.local_addr().expect("the bridge address");
    let serving = webview.clone();
    std::thread::spawn(move || serve(&listener, &serving, &viewer));

    let (passed, printed) = spec(&format!("http://{at}"));
    assert!(passed, "the phone-markup spec failed:\n{printed}");
    // A run that selected nothing exits 0 too; only a counted pass is one.
    assert!(
        printed.contains("Tests  1 passed (1)"),
        "the phone-markup spec did not run exactly one passing test:\n{printed}"
    );
}
