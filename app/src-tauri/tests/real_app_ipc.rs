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
