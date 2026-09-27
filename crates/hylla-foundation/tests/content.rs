//! Content is stored once, at the leaves, and the FULL raw bytes of the
//! artifact reproduce from the graph alone (DL-348 item 7).
//!
//! Contract later units must meet, because these tests read it:
//! - a serialized `contains` edge has unsigned integer fields whose names
//!   contain `ordinal`, `start` and `end` (e.g. `span_ordinal`, `span_start`,
//!   `span_end`); ordered by ordinal, each span ends at or before the next starts;
//! - leaf segments are located nodes with no `contains` child, and their
//!   `content` concatenated in `start_byte` order is the file's exact bytes.

mod support;

use std::collections::BTreeMap;

use hylla_model::{EdgeFamily, Node};
use support::*;

/// Leaf segments of `file`: located nodes in that file with no `contains`
/// child, ordered by start offset.
fn leaves<'a>(nodes: &'a [Node], edges: &[hylla_model::Edge], file: &str) -> Vec<&'a Node> {
    let mut out: Vec<&Node> = nodes
        .iter()
        .filter(|n| file_of(n).is_some_and(|f| f == file || f.ends_with(&format!("/{file}"))))
        .filter(|n| contains_children(edges, &n.core.id).is_empty())
        .collect();
    out.sort_by_key(|n| n.core.locator.as_ref().map(|l| l.start_byte));
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn file_bytes_reproduce_exactly_from_graph() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let mut mismatched = BTreeMap::new();
    for (path, bytes) in world.git.ingested_files(BRANCH) {
        let rebuilt: String = leaves(&nodes, &edges, &path)
            .iter()
            .filter_map(|n| n.core.content.as_deref())
            .collect();
        if rebuilt.as_bytes() != bytes.as_slice() {
            mismatched.insert(path, (bytes.len(), rebuilt.len()));
        }
    }
    assert!(
        mismatched.is_empty(),
        "{} fixture files do not reproduce byte-for-byte from their ordered leaf segments; \
         (file -> (original bytes, rebuilt bytes)) = {mismatched:#?}",
        mismatched.len()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn content_stored_once() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let stored: usize = world
        .nodes()
        .await
        .iter()
        .filter_map(|n| n.core.content.as_ref().map(String::len))
        .sum();
    let artifact: usize = world
        .git
        .ingested_files(BRANCH)
        .values()
        .map(Vec::len)
        .sum();
    assert!(
        stored == artifact,
        "nodes store {stored} content bytes for a {artifact}-byte artifact; every byte is stored \
         exactly once"
    );
}

/// A container's `contains` edges carry (ordinal, start, end) and replaying
/// them in ordinal order walks the container's bytes front to back.
#[tokio::test(flavor = "multi_thread")]
async fn span_edges_round_trip_order_and_offsets() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let area_sum = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .clone();
    let container = edges
        .iter()
        .find(|e| e.edge_family == EdgeFamily::Contains && e.to == area_sum)
        .map(|e| e.from.clone())
        .expect("precondition: something contains `area_sum`");
    let spans: Vec<serde_json::Value> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains && e.from == container)
        .map(|e| serde_json::to_value(e).expect("setup: edge serializes"))
        .collect();
    let field = |v: &serde_json::Value, key: &str| {
        v.as_object()
            .and_then(|o| o.iter().find(|(k, _)| k.contains(key)))
            .and_then(|(_, v)| v.as_u64())
    };
    let mut ordered: Vec<(Option<u64>, Option<u64>, Option<u64>)> = spans
        .iter()
        .map(|v| (field(v, "ordinal"), field(v, "start"), field(v, "end")))
        .collect();
    ordered.sort();
    let round_trips = !ordered.is_empty()
        && ordered
            .iter()
            .all(|(o, s, e)| o.is_some() && s.is_some() && e.is_some())
        && ordered.windows(2).all(|w| w[0].2 <= w[1].1);
    assert!(
        round_trips,
        "`contains` edges out of `{container}` carry no ordered (ordinal, start, end) span: \
         {spans:#?}"
    );
}
