//! A GDD session over the fixture artifact obeys the same foundation as ingest:
//! it records only artifact-relative paths, and an edit to a callee re-marks
//! everything above it for summary (DL-348 items 3 and 4).
//!
//! Contract later units must meet, because these tests read it:
//! - the edit is `hylla_graph_edit` over MCP, `leg = "edit_region"`, addressed by
//!   `artifact_id` + `branch` + `node_id` with `new_text`; its structured result
//!   carries `path`, the file the edit landed in;
//! - after the edit, the graph read at HEAD (no temporal pin) shows the session's
//!   rows;
//! - "owes a summary" = no enrichment, or enrichment with `review_due` set;
//! - the artifact node's id is `NodeIdBuilder::new(<artifact>).build()`,
//!   i.e. `<artifact_id>@<branch>` with no path segment.

mod support;

use hylla_model::Node;
use serde_json::json;
use support::*;

const AREA_SUM_EDITED: &str = "pub fn area_sum(sides: &[f64]) -> f64 {\n    sides.iter().map(|side| side * side * 2.0).sum()\n}";

/// Trusts the checkout, declares rust's server (the GDD code-language gate
/// requires one), serves, and edits `area_sum` through `hylla_graph_edit`.
async fn edit_area_sum(world: &Foundation) -> Result<serde_json::Value, serde_json::Value> {
    world.trust_checkout().await;
    world
        .declare_server("rust", "rust-analyzer", &["--stdio"])
        .await;
    let nodes = world.nodes().await;
    let callee = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .to_string();
    let mut mcp = world.serve().await;
    mcp.call(
        "hylla_graph_edit",
        json!({
            "artifact_id": ARTIFACT_ID,
            "branch": BRANCH,
            "leg": "edit_region",
            "node_id": callee,
            "new_text": AREA_SUM_EDITED,
        }),
    )
    .await
}

fn by_id<'a>(nodes: &'a [Node], id: &hylla_model::NodeId) -> Option<&'a Node> {
    nodes.iter().find(|n| &n.core.id == id)
}

#[tokio::test(flavor = "multi_thread")]
async fn ni_gdd_root_relative() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let edited = edit_area_sum(&world).await;
    let root = world.repo_root().as_str().to_owned();
    let canonical = std::fs::canonicalize(world.repo_root())
        .expect("setup: canonicalize checkout")
        .to_string_lossy()
        .into_owned();
    // A REFUSAL is scanned too, not short-circuited: the refusal text is a
    // surface an agent reads, and the mismatch a re-introduced absolute path
    // produces names the checkout root in it. Panicking here instead would make
    // "the edit succeeded" the only thing the assertion below can observe, and a
    // leak would be reported as an unrelated precondition failure.
    let mut recorded: Vec<String> = match &edited {
        Ok(result) => vec![result["path"].to_string()],
        Err(reply) => vec![reply.to_string()],
    };
    for n in world.nodes().await {
        recorded.push(n.core.id.to_string());
        if let Some(l) = &n.core.locator {
            recorded.push(l.file_path.to_string());
        }
    }
    let leaks: Vec<&String> = recorded
        .iter()
        .filter(|t| t.contains(&root) || t.contains(&canonical))
        .collect();
    assert!(
        leaks.is_empty(),
        "a GDD session over the fixture recorded {} checkout-absolute paths/ids (root `{root}`); \
         edit result path = {}, e.g. {:?}",
        leaks.len(),
        recorded[0],
        leaks.iter().take(3).collect::<Vec<_>>()
    );
    assert!(
        edited.is_ok(),
        "precondition: GDD edit of `area_sum` refused: {:?}",
        edited.as_ref().err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn gdd_edit_to_callee_marks_callers_stale() {
    let world = Foundation::new();
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.name)).await;
    if let Err(reply) = edit_area_sum(&world).await {
        panic!("precondition: GDD edit of `area_sum` refused: {reply}");
    }
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let caller = unit(&nodes, "rust/src/lib.rs", "total_area");
    let mut chain = vec![caller.core.id.clone()];
    chain.extend(ancestors(&edges, &caller.core.id));
    chain.push(artifact_node_id());
    let stale: Vec<(String, Option<bool>)> = chain
        .iter()
        .map(|id| (id.to_string(), by_id(&nodes, id).map(needs_resummary)))
        .collect();
    assert!(
        stale.iter().all(|(_, s)| *s == Some(true)),
        "after a GDD edit to callee `area_sum`, caller `total_area`, its containers and the \
         artifact node must all owe a new summary; (node, owes summary; None = no such node) = \
         {stale:#?}"
    );
}
