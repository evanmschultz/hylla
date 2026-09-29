//! Cross-file edges come from the language server (DL-348 item 1, DL-345 (1)).

mod support;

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

/// Ingests `language`'s own edge fixture alone and asserts a `calls` edge from
/// the `kind` unit `caller` (in `caller_file`) to the `kind` unit `callee` (in
/// `callee_file`), with the provenance the call-hierarchy pass owes.
async fn assert_cross_file_call_alone(
    language: &str,
    ignore: &'static [&'static str],
    kind: &str,
    (caller_file, caller): (&str, &str),
    (callee_file, callee): (&str, &str),
) {
    require_server(language);
    let world = Foundation::lsp_edges(language, ignore);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let from = &unit_of_kind(&nodes, caller_file, caller, kind).core.id;
    let to = &unit_of_kind(&nodes, callee_file, callee, kind).core.id;
    // The provenance is the literal the pass owes, never its constant: a
    // statically resolved edge would satisfy an identity-only check as well.
    let calls: BTreeSet<(String, String)> = edges
        .iter()
        .filter(|e| {
            e.edge_family == EdgeFamily::DependsOn
                && e.relation_kind.as_deref() == Some("calls")
                && &e.from == from
        })
        .map(|e| (e.to.to_string(), e.algo_provenance.to_string()))
        .collect();
    assert!(
        calls.contains(&(to.to_string(), "lsp.call_hierarchy@0.1.0".to_owned())),
        "no server-built `calls` edge {caller} ({caller_file}) -> {callee} ({callee_file}) from \
         the {language} server. `calls` out of {caller}: {calls:?}. Edges present: {:?}",
        relations_summary(&edges)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_c() {
    assert_cross_file_call_alone(
        "c",
        &["compile_flags.txt"],
        "code.function_definition",
        ("report.c", "report"),
        ("geometry.c", "square_area"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_cpp() {
    assert_cross_file_call_alone(
        "cpp",
        &["compile_flags.txt"],
        "code.function_definition",
        ("report.cpp", "report"),
        ("geometry.cpp", "square_area"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_edge_cross_file_csharp() {
    assert_cross_file_call_alone(
        "csharp",
        &["*.csproj"],
        "code.method_declaration",
        ("Report.cs", "Describe"),
        ("Geometry.cs", "SquareArea"),
    )
    .await;
}

// Java: `crates/hylla-foundation/pending/lsp_calls_csharp_java_ruby.rs`, blocked
// on bage naming a method after its return type. Ruby ships no server: none
// answers call hierarchy, so `crates/hylla-cli/tests/ingest_requires_server.rs`
// holds its refusal instead.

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
    // The exact set, not merely the presence of the wanted edge: the pass
    // drops a site the queried declaration holds itself, and `impl Shape for
    // Square` is such a site, so without that drop a second edge lands on the
    // impl block. Provenance is asserted as the literal the pass owes, never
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
