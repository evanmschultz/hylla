//! Opt-in count-only attribution over the real graph implementation and WKWebView IPC.
//! The observer's deadline does not cancel the underlying invoke or replace the product client.

#![cfg(all(target_os = "macos", feature = "wdio"))]

mod real_app;

use std::{
    path::Path,
    time::{Duration, Instant},
};

use real_app::RealApp;

const START: &str = r"
const [query, requestId, done] = [arguments[0], arguments[1], arguments[arguments.length - 1]];
if (window.__graphDiagnostic) { done({error: 'observer already active'}); return; }
const started = performance.now();
const state = { request_id: requestId, observer_deadline_ms: 10000, deadline_observed: false,
  underlying: 'pending' };
window.__graphDiagnostic = state;
const timer = setTimeout(() => { state.deadline_observed = true;
  state.deadline_observed_ms = performance.now() - started; }, 10000);
window.__TAURI_INTERNALS__.invoke('hylla_graph_view_diagnostic', {query, requestId})
  .then((reply) => {
    const v = reply.view;
    Object.assign(state, { underlying: 'resolved', settled_ms: performance.now() - started,
      native_return_us: reply.native_return_us, reply_request_id: reply.request_id,
      phases: reply.phases, nodes: v.nodes.length, edges: v.edges.length,
      node_total: v.node_total, edge_total: v.edge_total, truncated: v.truncated,
      excluded_nodes: v.excluded.nodes,
      excluded_edges_filtered: v.excluded.edges_dangling_filtered,
      excluded_edges_unresolved: v.excluded.edges_dangling_unresolved,
      concept_groups: v.concept_groups.length,
      name_utf8_bytes: v.nodes.reduce((sum, n) => sum + new TextEncoder().encode(n.name).length, 0) });
  }).catch(() => { state.underlying = 'rejected'; state.settled_ms = performance.now() - started; })
  .finally(() => clearTimeout(timer));
done({started: true});
";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires an owned data copy and a wdio desktop binary"]
async fn real_app_graph_phase_and_late_invoke_diagnostic() {
    let bin = real_app::wdio_bin("real_app_graph_phase_and_late_invoke_diagnostic");
    let data = std::env::var("HYLLA_GRAPH_DIAGNOSTIC_DATA").expect("owned data root required");
    let query =
        std::env::var("HYLLA_GRAPH_DIAGNOSTIC_QUERY").expect("explicit graph query JSON required");
    let query: serde_json::Value = serde_json::from_str(&query).expect("graph query JSON");
    let expected_nodes: u64 = std::env::var("HYLLA_GRAPH_DIAGNOSTIC_EXPECT_NODES")
        .expect("independently declared drawn node count required")
        .parse()
        .expect("node count");
    let expected_edges: u64 = std::env::var("HYLLA_GRAPH_DIAGNOSTIC_EXPECT_EDGES")
        .expect("independently declared edge count required")
        .parse()
        .expect("edge count");
    let mut app = RealApp::launch(&bin, Path::new(&data)).await;
    let owned_id = app
        .app
        .bundle_id()
        .expect("diagnostic requires an owned macOS background app")
        .to_owned();
    let wrapper = app.app.wrapper_path().expect("owned wrapper").to_owned();
    let bound = Instant::now() + Duration::from_secs(90);
    let observed = tokio::time::timeout_at(bound.into(), async {
        let start = app
            .run_async_with(START, serde_json::json!([query, 1]))
            .await;
        if start["started"] != true {
            return Err(format!("observer did not start: {start}"));
        }
        loop {
            let answer = app
                .run("return window.__graphDiagnostic || {underlying: 'observer-missing'};")
                .await;
            if answer["underlying"] != "pending" {
                return Ok(answer);
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await;
    // Dropping runs both the owned-app stop and its daemon cleanup, without a
    // WebDriver session-delete request that could outlive the observation bound.
    app.app.stop();
    drop(app);
    let cleanup_bound = Instant::now() + Duration::from_secs(10);
    loop {
        let apps = real_app::background::app_pids(&owned_id);
        let daemons = real_app::background::daemon_pids(&wrapper);
        if apps.is_empty() && daemons.is_empty() {
            break;
        }
        assert!(
            Instant::now() < cleanup_bound,
            "owned diagnostic cleanup incomplete: apps={apps:?}, daemons={daemons:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let answer = observed
        .expect("diagnostic external observation bound expired")
        .expect("diagnostic observer installation");
    // Only counts, durations and fixed labels leave the webview, never graph names or ids.
    println!("GRAPH_DIAGNOSTIC {answer}");
    assert_eq!(
        answer["underlying"], "resolved",
        "native invoke did not resolve"
    );
    assert_eq!(answer["reply_request_id"], answer["request_id"]);
    assert_eq!(answer["nodes"], expected_nodes);
    assert_eq!(answer["edges"], expected_edges);
    assert_eq!(answer["node_total"], expected_nodes);
    assert_eq!(answer["edge_total"], expected_edges);
    assert_eq!(answer["truncated"], false);
    let phases = answer["phases"].as_array().expect("native phases");
    let labels: Vec<_> = phases
        .iter()
        .map(|phase| phase["phase"].as_str().expect("phase label"))
        .collect();
    assert_eq!(
        labels,
        [
            "nodes_consume_including_filter",
            "node_filter_and_bookkeeping_elapsed",
            "edges_consume",
            "projection_and_edge_exclusions",
            "concept_groups",
            "api_return"
        ]
    );
    assert_eq!(
        phases[0]["nodes"].as_u64().expect("source nodes"),
        expected_nodes + answer["excluded_nodes"].as_u64().expect("excluded nodes")
    );
    assert_eq!(phases[2]["edges"], expected_edges);
    assert_eq!(phases[3]["name_utf8_bytes"], answer["name_utf8_bytes"]);
}
