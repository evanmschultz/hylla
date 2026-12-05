//! Summaries build up through the levels, a change re-summarises everything
//! above it, and statement-level nodes are graph-only.
//!
//! Contract later units must meet, because these tests read it:
//! - "owes a summary" = no enrichment, or enrichment with `review_due` set;
//! - the artifact node's id is `NodeIdBuilder::new(<artifact>).build()`, i.e.
//!   `<artifact_id>@<branch>` with no path segment;
//! - the callee's summary text appears verbatim in the caller's
//!   `enrichment_context` `Debug` rendering.

use crate::support;

use hylla_enrich::handlers::context::enrichment_context;
use hylla_model::{Node, SnapshotPredicate};
use support::*;

/// Ingests, summarises everything, then changes ONLY `area_sum`'s body and
/// re-ingests. Returns the world after the second ingest.
async fn callee_changed() -> Foundation {
    let world = Foundation::new();
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.name)).await;
    let mut files = world.git.files(BRANCH);
    let shapes = files
        .get_mut("rust/src/shapes.rs")
        .expect("setup: fixture has shapes.rs");
    let text = String::from_utf8(shapes.clone()).expect("setup: utf8");
    let changed = text.replace(
        "sides.iter().map(|side| side * side).sum()",
        "sides.iter().map(|side| side * side * 2.0).sum()",
    );
    assert_ne!(text, changed, "setup: area_sum body edit applied");
    *shapes = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "change area_sum");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
    world
}

fn by_id<'a>(nodes: &'a [Node], id: &hylla_model::NodeId) -> Option<&'a Node> {
    nodes.iter().find(|n| &n.core.id == id)
}

#[tokio::test(flavor = "multi_thread")]
async fn callee_change_marks_callers_containers_and_artifact_for_resummary() {
    let world = callee_changed().await;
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
        "after callee `area_sum` changed, caller `total_area`, its containers and the artifact \
         node must all owe a new summary; (node, owes summary) = {stale:#?}"
    );
}

/// The other half of carry-over: one that never drops is as wrong as one that
/// never keeps.
#[tokio::test(flavor = "multi_thread")]
async fn changed_function_loses_its_summary() {
    let world = callee_changed().await;
    let nodes = world.nodes().await;
    let changed = unit(&nodes, "rust/src/shapes.rs", "area_sum");
    assert!(
        needs_resummary(changed),
        "`area_sum`'s own bytes changed, so its summary must not be carried forward: \
         enrichment={:?}",
        changed.enrichment
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unrelated_function_keeps_summary() {
    let world = callee_changed().await;
    let nodes = world.nodes().await;
    let caller_marked = needs_resummary(unit(&nodes, "rust/src/lib.rs", "total_area"));
    let unrelated = unit(&nodes, "rust/src/lib.rs", "trimmed_len");
    assert!(
        caller_marked && !needs_resummary(unrelated),
        "a callee change must re-mark its callers and leave unrelated units alone: caller \
         `total_area` marked={caller_marked}, unrelated `trimmed_len` enrichment={:?}",
        unrelated.enrichment
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn caller_enrichment_context_contains_callee_summary() {
    const MARKER: &str = "AREA_SUM_SUMMARY_MARKER sums squared sides";
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let callee = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .clone();
    let caller = unit(&nodes, "rust/src/lib.rs", "total_area")
        .core
        .id
        .clone();
    world.summarize(&callee, MARKER).await;
    let store = Foundation::store(world.storage().await);
    let context = enrichment_context(
        &store,
        &world.eligibility().await,
        &scope(),
        &caller,
        SnapshotPredicate::at(world.head().await),
    )
    .await
    .expect("setup: enrichment context for total_area");
    assert!(
        format!("{context:?}").contains(MARKER),
        "the enrichment context for caller `total_area` does not carry its callee `area_sum`'s \
         summary; context = {context:?}"
    );
}

/// The summary prompts tell the model that an item's text opens with its doc
/// comment; this holds them to it for a documented function.
#[tokio::test(flavor = "multi_thread")]
async fn documented_function_context_opens_with_its_doc_line() {
    const DOC: &str = "/// AREA_SUM_DOC_MARKER sums the squares of the sides.";
    let mut files = fixture_files();
    let shapes = files
        .get_mut("rust/src/shapes.rs")
        .expect("setup: fixture has shapes.rs");
    let text = String::from_utf8(shapes.clone()).expect("setup: utf8");
    let documented = text.replace("pub fn area_sum(", &format!("{DOC}\npub fn area_sum("));
    assert_ne!(text, documented, "setup: doc line added above area_sum");
    *shapes = documented.into_bytes();
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let function = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .clone();
    let store = Foundation::store(world.storage().await);
    let context = enrichment_context(
        &store,
        &world.eligibility().await,
        &scope(),
        &function,
        SnapshotPredicate::at(world.head().await),
    )
    .await
    .expect("setup: enrichment context for area_sum");
    assert!(
        context
            .own_content
            .as_deref()
            .is_some_and(|text| text.starts_with(DOC)),
        "the enrichment context for documented `area_sum` does not open with its doc line; \
         own_content = {:?}",
        context.own_content
    );
}

/// `let square = Square { side };` inside `total_area` is a statement.
#[tokio::test(flavor = "multi_thread")]
async fn statement_node_is_never_summarized() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let statement = unit(&nodes, "rust/src/lib.rs", "square").core.id.clone();
    let offered = world.drain(|n| format!("summary of {}", n.core.name)).await;
    assert!(
        !offered.contains_key(&statement),
        "statement node `{statement}` was offered for summary at level {:?}; statement-level \
         nodes are graph-only",
        offered.get(&statement)
    );
}
