//! Drives the REAL desktop app — real window, real WKWebView, real `invoke()` —
//! over W3C WebDriver served from inside the running binary.
//!
//! Playwright reaches the devserver's HTTP arm only
//! (`app/src/lib/hylla/client.ts` dispatches on `transport.kind`), and
//! `tauri::test`'s `MockRuntime` has no webview at all, so the Tauri IPC arm is
//! reachable by nothing else.
//!
//! Opt-in: it opens a window and wants a real corpus, so it reports a named SKIP
//! rather than a silent pass when its declaration is absent.

mod real_app;

use std::time::{Duration, Instant};

use real_app::{RealApp, BIN_ENV};

/// A data root holding a `hylla.db` to serve. Used verbatim by hylla-config, so
/// it never reaches the developer's installed app state.
const DATA_ENV: &str = "HYLLA_REALAPP_DATA_DIR";
/// Where the WebDriver screenshot of the real window lands.
const SHOT_ENV: &str = "HYLLA_REALAPP_SHOT";

/// The dogfood corpus is ~179k nodes. A floor this far above zero cannot be met
/// by an empty store, a fixture, or a failed open — the failure modes that make
/// a UI test pass vacuously.
const MIN_NODES: u64 = 100_000;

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
    let app = RealApp::launch(&bin, std::path::Path::new(&data_dir)).await;

    // The window opens before the bundle has run, so the IPC bridge is not in
    // the document yet on the first look.
    let deadline = Instant::now() + Duration::from_secs(60);
    let value = loop {
        let value = app.run_async(INVOKE_GRAPH_STATS).await;
        if value["error"].is_null() {
            break value;
        }
        assert!(
            Instant::now() < deadline,
            "the real webview never served the IPC bridge: {value}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };

    let node_count = value["stats"]["node_count"]
        .as_u64()
        .unwrap_or_else(|| panic!("no stats.node_count in {value}"));
    assert!(
        node_count >= MIN_NODES,
        "real IPC returned {node_count} nodes, under the {MIN_NODES} floor — \
         the app opened an empty or wrong corpus"
    );

    if let Ok(shot) = std::env::var(SHOT_ENV) {
        app.screenshot(std::path::Path::new(&shot)).await;
    }
    drop(app.end().await);
    println!("real IPC node_count = {node_count}");
}
