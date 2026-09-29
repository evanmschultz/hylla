//! Drives the REAL desktop app — real window, real WKWebView, real `invoke()` —
//! over W3C WebDriver served from inside the running binary.
//!
//! Playwright reaches the devserver's HTTP arm only
//! (`app/src/lib/hylla/client.ts` dispatches on `transport.kind`), and
//! `tauri::test`'s `MockRuntime` has no webview at all, so the Tauri IPC arm is
//! reachable by nothing else. macOS ships no WKWebView WebDriver, which is why
//! the driver lives inside the app behind the off-by-default `wdio` feature.
//!
//! Opt-in: it opens a window and wants a real corpus, so it reports a named SKIP
//! rather than a silent pass when its declaration is absent.

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Path to a binary built with `--features wdio`.
const BIN_ENV: &str = "HYLLA_REALAPP_BIN";
/// A data root holding a `hylla.db` to serve. Used verbatim by hylla-config, so
/// it never reaches the developer's installed app state.
const DATA_ENV: &str = "HYLLA_REALAPP_DATA_DIR";
/// Where the WebDriver screenshot of the real window lands.
const SHOT_ENV: &str = "HYLLA_REALAPP_SHOT";

/// The dogfood corpus is ~179k nodes. A floor this far above zero cannot be met
/// by an empty store, a fixture, or a failed open — the failure modes that make
/// a UI test pass vacuously.
const MIN_NODES: u64 = 100_000;

/// Kills the app however the test leaves.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    let sock = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    sock.local_addr().expect("local addr").port()
}

async fn wait_for_status(client: &reqwest::Client, base: &str, child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            panic!("the app exited before serving WebDriver: {status}");
        }
        if let Ok(resp) = client.get(format!("{base}/status")).send().await {
            if resp.status().is_success() {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "no WebDriver /status at {base} within 90s"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn post_json(
    client: &reqwest::Client,
    url: String,
    body: serde_json::Value,
) -> serde_json::Value {
    let text = client
        .post(&url)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap_or_else(|e| panic!("POST {url}: {e}"))
        .text()
        .await
        .unwrap_or_else(|e| panic!("POST {url} body: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("POST {url} -> {text}: {e}"))
}

/// Asks the page to call the real command and hand the answer back, because
/// WebDriver's sync arm cannot await a promise.
const INVOKE_GRAPH_STATS: &str = r"
const done = arguments[arguments.length - 1];
const internals = window.__TAURI_INTERNALS__;
if (!internals || typeof internals.invoke !== 'function') {
  done({ error: 'no __TAURI_INTERNALS__.invoke in this document' });
} else {
  internals
    .invoke('hylla_graph_stats', { scope: null })
    .then((stats) => done({ stats }))
    .catch((e) => done({ error: String(e) }));
}
";

#[tokio::test(flavor = "multi_thread")]
async fn real_app_ipc_reports_the_real_corpus() {
    let (Ok(bin), Ok(data_dir)) = (std::env::var(BIN_ENV), std::env::var(DATA_ENV)) else {
        println!("SKIP real_app_ipc_reports_the_real_corpus: set {BIN_ENV} and {DATA_ENV}");
        return;
    };

    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let child = Command::new(&bin)
        .env("TAURI_WEBDRIVER_PORT", port.to_string())
        .env("HYLLA_DATA_DIR", &data_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {bin}: {e}"));
    let mut app = Reaped(child);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .expect("client");

    wait_for_status(&client, &base, &mut app.0).await;

    let session = post_json(
        &client,
        format!("{base}/session"),
        serde_json::json!({ "capabilities": { "alwaysMatch": {}, "firstMatch": [{}] } }),
    )
    .await;
    let session_id = session["value"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("no sessionId in {session}"))
        .to_owned();

    // The window opens before the bundle has run, so the IPC bridge is not in
    // the document yet on the first look.
    let deadline = Instant::now() + Duration::from_secs(60);
    let answer = loop {
        let answer = post_json(
            &client,
            format!("{base}/session/{session_id}/execute/async"),
            serde_json::json!({ "script": INVOKE_GRAPH_STATS, "args": [] }),
        )
        .await;
        if answer["value"]["error"].is_null() {
            break answer;
        }
        assert!(
            Instant::now() < deadline,
            "the real webview never served the IPC bridge: {answer}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let value = &answer["value"];

    let node_count = value["stats"]["node_count"]
        .as_u64()
        .unwrap_or_else(|| panic!("no stats.node_count in {answer}"));
    assert!(
        node_count >= MIN_NODES,
        "real IPC returned {node_count} nodes, under the {MIN_NODES} floor — \
         the app opened an empty or wrong corpus"
    );

    if let Ok(shot) = std::env::var(SHOT_ENV) {
        let png = client
            .get(format!("{base}/session/{session_id}/screenshot"))
            .send()
            .await
            .expect("screenshot")
            .text()
            .await
            .expect("screenshot body");
        let encoded: serde_json::Value = serde_json::from_str(&png).expect("screenshot json");
        let b64 = encoded["value"].as_str().expect("screenshot base64");
        std::fs::write(&shot, decode_b64(b64)).expect("write screenshot");
        println!("screenshot: {shot}");
    }

    let _ = client
        .delete(format!("{base}/session/{session_id}"))
        .send()
        .await;
    println!("real IPC node_count = {node_count}");
}

/// Calls each named command through the real bridge and reports how each
/// settled, so one round trip covers the control and every refusal.
const INVOKE_EACH: &str = r"
const [names, done] = [arguments[0], arguments[arguments.length - 1]];
const internals = window.__TAURI_INTERNALS__;
if (!internals || typeof internals.invoke !== 'function') {
  done({ error: 'no __TAURI_INTERNALS__.invoke in this document' });
} else {
  Promise.all(
    names.map((name) =>
      internals
        .invoke(name, {})
        .then((value) => ({ name, ok: true, value }))
        .catch((e) => ({ name, ok: false, error: String(e) })),
    ),
  ).then((results) => done({ results }));
}
";

/// The in-app AI chat's commands, which no MVP build serves over IPC: a hidden
/// button alone would leave the keychain one `invoke` away. Kept in step with `CHAT_ONLY_UNSERVED` in `shipped_commands.rs`,
/// which fails if the crate defines one this list could miss.
const CHAT_ONLY: &[&str] = &[
    "ai_http_request",
    "ai_http_stream",
    "lm_ping",
    "secrets_delete",
    "secrets_get",
    "secrets_get_all",
    "secrets_set",
];

/// Needs no corpus, only a wdio build and a data dir of its own, because the
/// refusal happens before any command body runs.
#[tokio::test(flavor = "multi_thread")]
async fn real_app_refuses_the_in_app_chat_commands() {
    let (Ok(bin), Ok(data_dir)) = (std::env::var(BIN_ENV), std::env::var(DATA_ENV)) else {
        println!("SKIP real_app_refuses_the_in_app_chat_commands: set {BIN_ENV} and {DATA_ENV}");
        return;
    };

    let port = free_port();
    let base = format!("http://127.0.0.1:{port}");
    let child = Command::new(&bin)
        .env("TAURI_WEBDRIVER_PORT", port.to_string())
        .env("HYLLA_DATA_DIR", &data_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {bin}: {e}"));
    let mut app = Reaped(child);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(5))
        .build()
        .expect("client");
    wait_for_status(&client, &base, &mut app.0).await;

    let session = post_json(
        &client,
        format!("{base}/session"),
        serde_json::json!({ "capabilities": { "alwaysMatch": {}, "firstMatch": [{}] } }),
    )
    .await;
    let session_id = session["value"]["sessionId"]
        .as_str()
        .unwrap_or_else(|| panic!("no sessionId in {session}"))
        .to_owned();

    // Control first: a served command with no side effect answers, so every
    // refusal below is the handler saying no, not a bridge that is not there.
    let mut names = vec!["pty_list_shells"];
    names.extend_from_slice(CHAT_ONLY);
    let deadline = Instant::now() + Duration::from_secs(60);
    let answer = loop {
        let answer = post_json(
            &client,
            format!("{base}/session/{session_id}/execute/async"),
            serde_json::json!({ "script": INVOKE_EACH, "args": [names] }),
        )
        .await;
        if answer["value"]["error"].is_null() {
            break answer;
        }
        assert!(
            Instant::now() < deadline,
            "the real webview never served the IPC bridge: {answer}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    let _ = client
        .delete(format!("{base}/session/{session_id}"))
        .send()
        .await;

    let results = answer["value"]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("no results in {answer}"));
    let control = &results[0];
    assert!(
        control["ok"] == true && control["value"].is_array(),
        "the control command did not answer, so the refusals prove nothing: {control}"
    );
    for (name, got) in CHAT_ONLY.iter().zip(&results[1..]) {
        assert_eq!(
            got["name"], *name,
            "results came back out of order: {answer}"
        );
        let refused = got["ok"] == false
            && got["error"]
                .as_str()
                .is_some_and(|e| e.contains(&format!("Command {name} not found")));
        assert!(refused, "{name} was not refused as unknown over IPC: {got}");
    }
    println!(
        "real IPC refused {} chat commands; control answered {}",
        CHAT_ONLY.len(),
        control["value"]
    );
}

/// Standard base64 with no dependency: the screenshot is the only decoder this
/// tier needs, and a new dependency for it would outweigh sixteen lines.
fn decode_b64(input: &str) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for byte in input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
    {
        let index = TABLE
            .iter()
            .position(|c| *c == byte)
            .unwrap_or_else(|| panic!("not base64: {byte:?}")) as u32;
        acc = (acc << 6) | index;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}
