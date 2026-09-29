//! Launches the REAL desktop app built with `--features wdio` and talks W3C
//! WebDriver to the server it runs inside itself. macOS ships no WKWebView
//! WebDriver, so this is the only way a test reaches the real window, webview
//! and `invoke()`.

#![allow(dead_code)]

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Path to a binary built with `--features wdio`.
pub const BIN_ENV: &str = "HYLLA_REALAPP_BIN";

/// Kills the app however the test leaves.
pub struct Reaped(pub Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        // Best effort: the process may already be gone, and a drop cannot fail.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    let sock = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    sock.local_addr().expect("local addr").port()
}

/// One running app and one WebDriver session on it.
pub struct RealApp {
    pub app: Reaped,
    client: reqwest::Client,
    base: String,
    session: String,
}

impl RealApp {
    /// Starts `bin` on `data_dir` and opens a session once its WebDriver answers.
    pub async fn launch(bin: &str, data_dir: &Path) -> Self {
        let port = free_port();
        let base = format!("http://127.0.0.1:{port}");
        let child = Command::new(bin)
            .env("TAURI_WEBDRIVER_PORT", port.to_string())
            .env("HYLLA_DATA_DIR", data_dir)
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
        let session = session["value"]["sessionId"]
            .as_str()
            .unwrap_or_else(|| panic!("no sessionId in {session}"))
            .to_owned();
        Self {
            app,
            client,
            base,
            session,
        }
    }

    /// Runs `script` in the page with WebDriver's async arm; the script hands
    /// its answer to the callback it receives last.
    pub async fn run_async(&self, script: &str) -> serde_json::Value {
        self.run_async_with(script, serde_json::json!([])).await
    }

    /// [`Self::run_async`] with `args` as the script's leading arguments.
    pub async fn run_async_with(&self, script: &str, args: serde_json::Value) -> serde_json::Value {
        let answer = post_json(
            &self.client,
            format!("{}/session/{}/execute/async", self.base, self.session),
            serde_json::json!({ "script": script, "args": args }),
        )
        .await;
        answer["value"].clone()
    }

    /// Re-runs `script` until its answer carries `"ok": true`, or panics with
    /// the last answer once `within` has passed.
    pub async fn until_ok(&self, what: &str, within: Duration, script: &str) -> serde_json::Value {
        let deadline = Instant::now() + within;
        loop {
            let value = self.run_async(script).await;
            if value["ok"] == serde_json::Value::Bool(true) {
                return value;
            }
            assert!(Instant::now() < deadline, "{what}: last answer {value}");
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// Writes the real window's pixels to `path`.
    ///
    /// Refuses when the page is not visible: WebKit stops painting a hidden or
    /// occluded window, so its pixels would show an earlier state than the DOM
    /// the test just asserted on.
    pub async fn screenshot(&self, path: &Path) {
        let seen = self
            .run_async(
                "const done = arguments[arguments.length - 1];
                 requestAnimationFrame(() => done({ visibility: document.visibilityState }));
                 setTimeout(() => done({ visibility: document.visibilityState, painted: false }), 2000);",
            )
            .await;
        assert!(
            seen["visibility"] == "visible" && seen.get("painted").is_none(),
            "the window is not painting ({seen}); a screenshot now would show a stale frame. \
             Bring the app's window to the front and re-run."
        );
        let body = self
            .client
            .get(format!("{}/session/{}/screenshot", self.base, self.session))
            .send()
            .await
            .expect("screenshot")
            .text()
            .await
            .expect("screenshot body");
        let encoded: serde_json::Value = serde_json::from_str(&body).expect("screenshot json");
        let b64 = encoded["value"].as_str().expect("screenshot base64");
        std::fs::write(path, decode_b64(b64)).expect("write screenshot");
        println!("screenshot: {}", path.display());
    }

    /// Ends the session; the app stops when this value drops.
    pub async fn end(self) -> Reaped {
        // Best effort: the app is killed on drop whether or not this lands.
        let _ = self
            .client
            .delete(format!("{}/session/{}", self.base, self.session))
            .send()
            .await;
        self.app
    }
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
