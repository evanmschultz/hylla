//! Cross-file edges come from the language server.

use crate::support;

use std::collections::BTreeSet;

use hylla_model::EdgeFamily;
use support::*;

/// Ingests the fixture with every server present and asserts a `calls` edge
/// from `caller` (in `caller_file`) to `callee` (in `callee_file`).
async fn assert_cross_file_call(
    language: &str,
    caller_file: &str,
    caller: &str,
    callee_file: &str,
    callee: &str,
) {
    require_server(language);
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let from = &unit(&nodes, caller_file, caller).core.id;
    let to = &unit(&nodes, callee_file, callee).core.id;
    assert!(
        has_relation(&edges, from, to, "calls"),
        "no `calls` edge {caller} ({caller_file}) -> {callee} ({callee_file}): cross-file call \
         edges from the {language} server are not built. Edges present: {:?}",
        relations_summary(&edges)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_rust() {
    assert_cross_file_call(
        "rust",
        "rust/src/lib.rs",
        "total_area",
        "rust/src/shapes.rs",
        "area_sum",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_python() {
    assert_cross_file_call(
        "python",
        "python/pkg/report.py",
        "report",
        "python/pkg/geometry.py",
        "square_area",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_typescript() {
    assert_cross_file_call(
        "typescript",
        "typescript/report.ts",
        "report",
        "typescript/geometry.ts",
        "squareArea",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_javascript() {
    assert_cross_file_call(
        "javascript",
        "javascript/report.js",
        "volumeReport",
        "javascript/geometry.js",
        "cubeVolume",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_go() {
    assert_cross_file_call(
        "go",
        "go/report/report.go",
        "Report",
        "go/geometry/area.go",
        "Describe",
    )
    .await;
}

/// Static resolution is never a source of cross-file edges: every one comes
/// from a language server.
#[tokio::test(flavor = "multi_thread")]
async fn no_cross_file_edge_has_static_provenance() {
    require_all_servers();
    let world = Foundation::new();
    world.ingest_ok().await;
    let edges = world.edges().await;
    let static_edges: Vec<String> = edges
        .iter()
        .filter(|e| {
            e.edge_family == EdgeFamily::DependsOn
                && (e.algo_provenance.starts_with("hylla-ingest.xfile_imports")
                    || e.algo_provenance
                        .starts_with("hylla-ingest.xfile_references"))
        })
        .map(|e| format!("{} -[{}]-> {}", e.from, e.algo_provenance, e.to))
        .collect();
    assert!(
        static_edges.is_empty(),
        "{} cross-file edges come from static resolution, not a language server: {static_edges:#?}",
        static_edges.len()
    );
}

/// `impl Shape for Square` is an `implements` edge the server reports.
#[tokio::test(flavor = "multi_thread")]
async fn implements_edge_from_server_rust() {
    require_server("rust");
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let square = &unit(&nodes, "rust/src/shapes.rs", "Square").core.id;
    let shape_trait = nodes
        .iter()
        .find(|n| n.core.name == "Shape" && n.core.kind.ends_with("trait_item"))
        .map(|n| n.core.id.clone())
        .expect("precondition: trait `Shape` node exists");
    // The exact set, not merely the presence of the wanted edge. Asked about
    // the trait, the server names a site inside `impl Shape for Square`, whose
    // innermost declaration is the impl block, not the trait: that site is
    // followed to `Square`, the one wanted edge. Asked about the impl block
    // itself, the server names the block's own header, a site the queried
    // declaration holds itself: the pass drops it, so no second edge lands on
    // the impl block. Provenance is asserted as the literal the pass owes, never
    // that pass's own constant: a statically resolved edge satisfies an
    // identity-only assertion just as well, and a constant compared to itself
    // locks nothing.
    let from_square: BTreeSet<(String, String)> = edges
        .iter()
        .filter(|e| {
            e.edge_family == EdgeFamily::DependsOn
                && e.relation_kind.as_deref() == Some("implements")
                && &e.from == square
        })
        .map(|e| (e.to.to_string(), e.algo_provenance.to_string()))
        .collect();
    assert_eq!(
        from_square,
        BTreeSet::from([(
            shape_trait.to_string(),
            "lsp.implementation@0.1.0".to_owned(),
        )]),
        "`implements` edges out of Square are not exactly the one rust-analyzer reports for the \
         trait `Shape`. Edges present: {:?}",
        relations_summary(&edges)
    );
}
