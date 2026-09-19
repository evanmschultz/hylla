//! Function-level units embed their content AND their summary; containers
//! embed ONLY their summary; statement-level nodes embed nothing; the rule is
//! a per-language declaration (DL-348 item 6).
//!
//! Contract later units must meet, because these tests read it:
//! - `node_embeddings` has a text column `facet`; an open row's value is
//!   `content` or `summary`;
//! - the serialized ingest report has an object key containing `rule` whose
//!   value names each code language whose declaration decided its embedding
//!   units (`rust`, `python`, `typescript`, `javascript`, `go`).

mod support;

use std::collections::BTreeSet;

use support::*;

fn both() -> BTreeSet<String> {
    ["content".to_owned(), "summary".to_owned()].into()
}

#[tokio::test(flavor = "multi_thread")]
async fn function_node_holds_content_and_summary_vectors_independently() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let id = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .clone();
    world
        .summarize(&id, "area_sum adds the squares of every side")
        .await;
    let held = facets(&world.raw().await, &id).await;
    assert!(
        held.as_ref() == Ok(&both()),
        "`area_sum` must hold one content vector and one summary vector side by side; \
         facets = {held:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn statement_node_has_no_vector() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let statement = unit(&nodes, "rust/src/lib.rs", "square").core.id.clone();
    let rows = vector_rows(&world.raw().await, &statement).await;
    assert!(
        rows == 0,
        "statement node `{statement}` (a `let` inside `total_area`) holds {rows} vector rows; \
         statement-level nodes are graph-only"
    );
}

/// Every vector row names the per-language declaration that made its node an
/// embedding unit, so the rule is traceable rather than compiled in.
#[tokio::test(flavor = "multi_thread")]
async fn embedding_rule_traceable_to_language_declaration() {
    let world = Foundation::new();
    let report = world.ingest_ok().await;
    let json = serde_json::to_value(&report).expect("setup: report serializes");
    let languages = ["rust", "python", "typescript", "javascript", "go"];
    fn rule_entries(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    if k.contains("rule") {
                        out.push(v.to_string());
                    }
                    rule_entries(v, out);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|i| rule_entries(i, out)),
            _ => {}
        }
    }
    let mut entries = Vec::new();
    rule_entries(&json, &mut entries);
    let untraced: Vec<&str> = languages
        .into_iter()
        .filter(|l| !entries.iter().any(|e| e.contains(l)))
        .collect();
    assert!(
        untraced.is_empty(),
        "the ingest report names no embedding-rule declaration for {untraced:?}; report = {json}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn function_unit_has_content_and_summary_vectors() {
    let world = Foundation::new();
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.name)).await;
    let nodes = world.nodes().await;
    let conn = world.raw().await;
    let units = [
        ("rust/src/shapes.rs", "area_sum"),
        ("python/pkg/geometry.py", "square_area"),
        ("typescript/geometry.ts", "squareArea"),
        ("javascript/geometry.js", "cubeVolume"),
        ("go/geometry/area.go", "SquareArea"),
    ];
    let mut observed = Vec::new();
    for (file, name) in units {
        let id = unit(&nodes, file, name).core.id.clone();
        observed.push((name, facets(&conn, &id).await));
    }
    assert!(
        observed.iter().all(|(_, f)| f.as_ref() == Ok(&both())),
        "every summarised function unit must hold a content and a summary vector; \
         observed = {observed:?}"
    );
}

/// The container holding `area_sum` embeds its summary and never raw content.
#[tokio::test(flavor = "multi_thread")]
async fn container_has_summary_vector_only() {
    let world = Foundation::new();
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.name)).await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let area_sum = unit(&nodes, "rust/src/shapes.rs", "area_sum")
        .core
        .id
        .clone();
    let conn = world.raw().await;
    let mut observed = Vec::new();
    for container in ancestors(&edges, &area_sum) {
        observed.push((container.to_string(), facets(&conn, &container).await));
    }
    let only_summary: BTreeSet<String> = ["summary".to_owned()].into();
    assert!(
        !observed.is_empty()
            && observed
                .iter()
                .all(|(_, f)| f.as_ref() == Ok(&only_summary)),
        "every container above `area_sum` must hold exactly one summary vector and no content \
         vector; observed = {observed:?}"
    );
}
