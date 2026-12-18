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

use crate::real_app;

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

/// The desktop opens the map on the supplied test copy, never the installed store.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "opens a test window: requires a million-node corpus copy and a wdio build"]
async fn real_app_reopens_the_large_graph() {
    let data = std::env::var(DATA_ENV).expect("set HYLLA_REALAPP_DATA_DIR to a test copy");
    real_app::run_specs_on(
        "real_app_reopens_the_large_graph",
        &["tests/real-app/graph-reopen.test.ts"],
        std::path::Path::new(&data),
        &[],
    )
    .await;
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

/// The removed in-app AI chat's commands: its keychain, its direct model proxy
/// and its provider ping. The app defines none of them, and the real app must
/// answer each as a command it does not have.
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

    let app = RealApp::launch(&bin, std::path::Path::new(&data_dir)).await;

    // Control first: a served command with no side effect answers, so every
    // refusal below is the handler saying no, not a bridge that is not there.
    let mut names = vec!["pty_list_shells"];
    names.extend_from_slice(CHAT_ONLY);
    let deadline = Instant::now() + Duration::from_secs(60);
    let answer = loop {
        let answer = app
            .run_async_with(INVOKE_EACH, serde_json::json!([names]))
            .await;
        if answer["error"].is_null() {
            break answer;
        }
        assert!(
            Instant::now() < deadline,
            "the real webview never served the IPC bridge: {answer}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    drop(app.end().await);

    let results = answer["results"]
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
