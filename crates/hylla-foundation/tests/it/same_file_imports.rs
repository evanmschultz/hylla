//! A use of a name its own file declares, imported through `use super::Foo;`
//! in an inline `mod tests`, is a `references` edge from the using unit to the
//! declaration, by rust-analyzer's own answer and under an origin of its own.
//! A re-ingest that leaves the file alone keeps the edge; one that changes the
//! use replaces it.

use crate::support;

use std::collections::BTreeSet;

use hylla_model::{Edge, EdgeFamily, Node, NodeId};
use support::*;

const PROVENANCE: &str = "lsp.definition.same_file@0.1.0";

const CARGO: &str = "[package]\nname = \"same_file\"\nversion = \"0.1.0\"\n\
                     edition = \"2021\"\npublish = false\n\n[workspace]\n\n[dependencies]\n";

/// `builds` uses `Foo` as a value through a named import; `counts` uses `LIMIT`
/// only through a glob, which the parser marks as no imported name.
const LIB: &str = "pub struct Foo;\n\npub const LIMIT: u32 = 3;\n\n\
                   pub fn make() -> Foo {\n    Foo\n}\n\n\
                   #[cfg(test)]\nmod named {\n    use super::Foo;\n\n    #[test]\n    \
                   fn builds() {\n        let _made = Foo;\n    }\n}\n\n\
                   #[cfg(test)]\nmod glob {\n    use super::*;\n\n    #[test]\n    \
                   fn counts() {\n        let _limit: u32 = LIMIT;\n    }\n}\n";

/// A file no unit of `src/lib.rs` depends on.
const README: &str = "# same_file\n\nOne crate.\n";

fn files() -> Files {
    Files::from([
        ("Cargo.toml".to_owned(), CARGO.into()),
        ("src/lib.rs".to_owned(), LIB.into()),
        ("README.md".to_owned(), README.into()),
    ])
}

/// The one node of `src/lib.rs` named `name` whose kind ends with `kind`.
fn declared(nodes: &[Node], kind: &str, name: &str) -> NodeId {
    let hits: Vec<&Node> = nodes
        .iter()
        .filter(|n| {
            n.core.name.as_str() == name
                && n.core.kind.ends_with(kind)
                && file_of(n) == Some("src/lib.rs")
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "precondition: one {kind} `{name}` in src/lib.rs"
    );
    hits[0].core.id.clone()
}

/// Every open edge of the same-file origin, as (from, to, verb).
fn same_file(edges: &[Edge]) -> BTreeSet<(NodeId, NodeId, String)> {
    edges
        .iter()
        .filter(|e| e.algo_provenance.as_str() == PROVENANCE)
        .map(|e| {
            assert_eq!(e.edge_family, EdgeFamily::DependsOn, "{e:?}");
            (
                e.from.clone(),
                e.to.clone(),
                e.relation_kind.as_deref().unwrap_or("-").to_owned(),
            )
        })
        .collect()
}

/// Commits the tree with `edit` applied to `path`, and ingests it.
async fn reingest_with(world: &Foundation, path: &str, edit: impl Fn(&str) -> String) {
    let mut files = world.git.files(BRANCH);
    let bytes = files.get_mut(path).expect("setup: file present");
    let text = String::from_utf8(bytes.clone()).expect("setup: utf8");
    let changed = edit(&text);
    assert_ne!(text, changed, "setup: edit to {path} applied");
    *bytes = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "edit");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn value_and_macro_uses_reach_their_definitions() {
    require_server("rust");
    let mut tree = files();
    tree.insert(
        "src/lib.rs".to_owned(),
        b"fn handler() {}\nfn get(_: fn()) {}\npub fn router() { get(handler); }\n\
          fn helper() -> u32 { 1 }\nmod tests {\n    use super::helper;\n    #[test]\n    fn check() { assert_eq!(helper(), 1); }\n}\n"
            .to_vec(),
    );
    let world = Foundation::with_files(tree);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let links = same_file(&world.edges().await);
    for (source, target) in [("router", "handler"), ("check", "helper")] {
        assert!(
            links.contains(&(
                declared(&nodes, "function_item", source),
                declared(&nodes, "function_item", target),
                "references".to_owned(),
            )),
            "missing {source} → {target}: {links:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn constructor_and_match_reach_the_declared_types() {
    require_server("rust");
    let mut tree = files();
    tree.insert(
        "src/lib.rs".to_owned(),
        b"pub struct Ring { size: usize }
impl Ring {
    pub fn new() -> Self { Self::restore() }
    fn restore() -> Self { Self { size: 1 } }
}
pub enum Room { Halves(usize), Shared { kept: usize } }
pub fn walk(room: &Room) -> usize {
    match room { Room::Halves(_) => 0, Room::Shared { kept, .. } => *kept }
}
"
        .to_vec(),
    );
    let world = Foundation::with_files(tree);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let links = same_file(&world.edges().await);
    let missing: Vec<_> = [
        ("new", "struct_item", "Ring"),
        ("walk", "enum_item", "Room"),
    ]
    .into_iter()
    .filter(|(from, kind, to)| {
        !links.contains(&(
            declared(&nodes, "function_item", from),
            declared(&nodes, kind, to),
            "references".to_owned(),
        ))
    })
    .collect();
    assert!(missing.is_empty(), "missing {missing:?}; stored {links:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typescript_module_constant_is_a_reference_target_but_a_local_is_not() {
    require_server("typescript");
    let world = Foundation::with_files(Files::from([
        ("tsconfig.json".to_owned(), r#"{"compilerOptions":{"target":"ES2022","strict":true,"noEmit":true},"include":["*.ts"]}"#.into()),
        ("limits.ts".to_owned(), "export const LIMIT = 1;\nexport function read() { return LIMIT; }\nexport function shadow(LIMIT: number) { return LIMIT; }\nexport function local() { const INNER = 2; return INNER; }\n".into()),
    ]));
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let read = unit(&nodes, "limits.ts", "read");
    let limit = unit(&nodes, "limits.ts", "LIMIT");
    assert_eq!(limit.core.kind.as_str(), "code.lexical_declaration");
    assert_eq!(
        same_file(&world.edges().await),
        BTreeSet::from([(
            read.core.id.clone(),
            limit.core.id.clone(),
            "references".to_owned(),
        )])
    );
    check_constant_readers(&world, &read.core.id, &limit.core.id).await;
}

async fn check_constant_readers(world: &Foundation, read: &NodeId, limit: &NodeId) {
    use hylla_search::analytics::{FlowMode, FlowRequest, flow_view_at_head, graph_view};
    let storage = world.storage().await;
    let graph = graph_view(&storage, &scope(), &[], false, false)
        .await
        .unwrap();
    assert!(graph.nodes.iter().any(|n| &n.id == limit && !n.enriched));
    assert!(graph.edges.iter().any(|e| &e.from == read
        && &e.to == limit
        && e.relation_kind.as_deref() == Some("references")));

    let request = FlowRequest {
        focus: read.clone(),
        mode: FlowMode::Deps,
        hops_up: Some(0),
        hops_down: Some(1),
        max_nodes: None,
        max_edges_per_node: None,
    };
    let flow = flow_view_at_head(&storage, &scope(), &request)
        .await
        .unwrap();
    assert!(flow.nodes.iter().any(|n| &n.id == limit && n.column == 1));
    assert!(
        flow.edges
            .iter()
            .any(|e| &e.from == read && &e.to == limit && e.verb.as_deref() == Some("references"))
    );

    let mut client = world.serve().await;
    let nav = client
        .call(
            "hylla_graph_nav",
            serde_json::json!({
                "artifact_id": ARTIFACT_ID, "branch": BRANCH, "start": limit,
                "direction": "in", "max_hops": 1, "edge_kinds": ["references", "calls", "imports"]
            }),
        )
        .await
        .unwrap();
    let edges = nav["edges"].as_array().expect("navigation edges");
    assert_eq!(edges.len(), 1, "{nav}");
    assert_eq!(edges[0]["from"], read.to_string());
    assert_eq!(edges[0]["to"], limit.to_string());
    assert_eq!(edges[0]["kind"], "references");
}

fn expected_links(nodes: &[Node], builds_target: NodeId) -> BTreeSet<(NodeId, NodeId, String)> {
    [
        ("builds", builds_target),
        ("make", declared(nodes, "struct_item", "Foo")),
        ("counts", declared(nodes, "const_item", "LIMIT")),
    ]
    .map(|(source, target)| {
        (
            declared(nodes, "function_item", source),
            target,
            "references".to_owned(),
        )
    })
    .into()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_same_file_import_in_an_inline_test_module_is_a_references_edge() {
    require_server("rust");
    let world = Foundation::with_files(files());
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    assert_eq!(
        same_file(&edges),
        expected_links(&nodes, declared(&nodes, "struct_item", "Foo")),
        "Edges present: {:?}; uses left unresolved: {:?}",
        relations_summary(&edges),
        report.ingest.unresolved_imports
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_same_file_import_edge_is_kept_by_a_re_ingest_and_replaced_when_its_use_changes() {
    require_server("rust");
    let world = Foundation::with_files(files());
    world.ingest_ok().await;
    let before: Vec<Edge> = world
        .edges()
        .await
        .into_iter()
        .filter(|e| e.algo_provenance.as_str() == PROVENANCE)
        .collect();
    assert_eq!(before.len(), 3, "named, direct and glob uses");

    reingest_with(&world, "README.md", |t| {
        t.replace("One crate.", "One small crate.")
    })
    .await;
    let kept: Vec<Edge> = world
        .edges()
        .await
        .into_iter()
        .filter(|e| e.algo_provenance.as_str() == PROVENANCE)
        .collect();
    assert_eq!(
        kept, before,
        "a re-ingest that left src/lib.rs alone rewrote or dropped its same-file edge"
    );

    reingest_with(&world, "src/lib.rs", |t| {
        t.replace("use super::Foo;", "use super::make;")
            .replace("let _made = Foo;", "let _made = make();")
    })
    .await;
    let nodes = world.nodes().await;
    assert_eq!(
        same_file(&world.edges().await),
        expected_links(&nodes, declared(&nodes, "function_item", "make")),
        "the edge to `Foo` is closed and the new use is an edge"
    );
}
