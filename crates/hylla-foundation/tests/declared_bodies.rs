//! A container declared by name alone takes its body from the file the language
//! server names, so its summary is grounded in that file's summary and the chain
//! above it reaches the artifact (DL-348 items 1-3).
//!
//! Measured on the `fixtures/e2e-seed` crate: `pub mod report;` held 18 bytes and
//! no edge, an agent refused to summarise it, and `src/lib.rs` and the artifact
//! waited on it forever.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use hylla_enrich::handlers::context::enrichment_context;
use hylla_enrich::handlers::ready::enrichment_ready_snapshot;
use hylla_enrich::{Eligibility, EligibilityPolicy as _};
use hylla_model::{EdgeFamily, Node, NodeId, SnapshotPredicate};
use support::*;

fn e2e_seed_dir() -> String {
    format!(
        "{}/../../fixtures/e2e-seed",
        hylla_test_support::test_package_dir_str()
    )
}

const MODULES: [&str; 3] = ["inventory", "pricing", "report"];

/// The seed crate's code. Its lockfile is dependency data this harness's
/// eligibility declaration has no class for, and no module chain runs through it.
fn seed_files() -> Files {
    let mut files = files_under(&e2e_seed_dir());
    files
        .remove("Cargo.lock")
        .expect("precondition: the seed crate carries a lockfile");
    files
}

fn declaration<'a>(nodes: &'a [Node], module: &str) -> &'a Node {
    let hits: Vec<&Node> = nodes
        .iter()
        .filter(|n| {
            n.core.name.as_str() == module
                && n.core.kind.ends_with("mod_item")
                && file_of(n) == Some("src/lib.rs")
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "precondition: one `pub mod {module};` node in src/lib.rs"
    );
    hits[0]
}

fn file_node(nodes: &[Node], path: &str) -> NodeId {
    nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND && n.core.name == path
        })
        .unwrap_or_else(|| panic!("precondition: file node `{path}`"))
        .core
        .id
        .clone()
}

/// Every `pub mod x;` depends on `src/x.rs`, by the server's own answer, and on
/// nothing else of its kind.
#[tokio::test(flavor = "multi_thread")]
async fn a_module_declaration_depends_on_the_file_it_declares() {
    require_server("rust");
    let world = Foundation::with_files(seed_files());
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    // Only a container holding no member of its own is asked: an impl block or
    // `mod tests { .. }` has a body, and asking it would link it to whatever
    // its name resolves to.
    let referencing: BTreeSet<&NodeId> = edges
        .iter()
        .filter(|e| e.relation_kind.as_deref() == Some("references"))
        .map(|e| &e.from)
        .collect();
    let declarations: BTreeSet<&NodeId> = MODULES
        .iter()
        .map(|m| &declaration(&nodes, m).core.id)
        .collect();
    assert_eq!(referencing, declarations);
    for module in MODULES {
        let decl = &declaration(&nodes, module).core.id;
        let body = file_node(&nodes, &format!("src/{module}.rs"));
        let out: BTreeSet<(String, String, String)> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::DependsOn && &e.from == decl)
            .map(|e| {
                (
                    e.relation_kind.as_deref().unwrap_or("-").to_owned(),
                    e.to.to_string(),
                    e.algo_provenance.to_string(),
                )
            })
            .collect();
        assert_eq!(
            out,
            BTreeSet::from([(
                "references".to_owned(),
                body.to_string(),
                "lsp.definition@0.1.0".to_owned(),
            )]),
            "`pub mod {module};` must depend on exactly its module file. Edges present: {:?}",
            relations_summary(&edges)
        );
    }
}

/// An inherent impl in its own file of a type declared in another: the impl
/// holds its members, and its name resolves to `src/report.rs`.
const AUDIT_RS: &str = "use crate::report::Report;\n\n\
                        impl Report {\n    \
                        /// Whether any line is flagged.\n    \
                        pub fn audited(&self) -> bool {\n        true\n    }\n}\n";

/// `src/lib.rs` with one more module declaration appended.
fn with_module(files: &mut Files, module: &str) {
    files
        .get_mut("src/lib.rs")
        .expect("precondition: the seed crate carries src/lib.rs")
        .extend_from_slice(format!("\npub mod {module};\n").as_bytes());
}

/// A container that holds members of its own is never asked, even when its
/// name resolves in another file: `impl Report { .. }` in `src/audit.rs` names
/// the struct in `src/report.rs`, and linking it there would be a false
/// dependency the frontier waits on.
#[tokio::test(flavor = "multi_thread")]
async fn a_container_holding_members_is_never_asked() {
    require_server("rust");
    let mut files = seed_files();
    with_module(&mut files, "audit");
    files.insert("src/audit.rs".to_owned(), AUDIT_RS.as_bytes().to_vec());
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;

    let impls: Vec<&Node> = nodes
        .iter()
        .filter(|n| n.core.kind.ends_with("impl_item") && file_of(n) == Some("src/audit.rs"))
        .collect();
    assert_eq!(impls.len(), 1, "precondition: one impl in src/audit.rs");
    let the_impl = &impls[0].core.id;
    assert!(
        edges
            .iter()
            .any(|e| e.edge_family == EdgeFamily::Contains && &e.from == the_impl),
        "precondition: the impl holds a member"
    );

    let referencing: BTreeSet<&NodeId> = edges
        .iter()
        .filter(|e| e.relation_kind.as_deref() == Some("references"))
        .map(|e| &e.from)
        .collect();
    let declarations: BTreeSet<&NodeId> = MODULES
        .iter()
        .chain(&["audit"])
        .map(|m| &declaration(&nodes, m).core.id)
        .collect();
    assert_eq!(
        referencing, declarations,
        "only the body-less `pub mod` declarations are linked; the impl is not"
    );
}

/// A `mod x;` whose file does not exist has no body for the server to name.
/// The ingest names it in its report as a gap, rather than leaving a summary
/// grounded in nothing to pass as a linked one.
#[tokio::test(flavor = "multi_thread")]
async fn a_declaration_the_server_places_nowhere_is_a_reported_gap() {
    require_server("rust");
    let mut files = seed_files();
    with_module(&mut files, "ghost");
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let ghost = declaration(&nodes, "ghost").core.id.to_string();
    assert_eq!(
        report.ingest.declared_body_gaps,
        [hylla_ingest::DeclaredBodyGap {
            node_id: ghost,
            reason: hylla_ingest::DeclaredBodyGapReason::ServerPlacedNowhere,
        }]
    );
}

/// The declaration is offered only after its body carries a summary, its
/// context hands that summary over, and draining the frontier summarises every
/// eligible node up to the artifact.
#[tokio::test(flavor = "multi_thread")]
async fn the_whole_chain_up_to_the_artifact_becomes_eligible() {
    require_server("rust");
    let world = Foundation::with_files(seed_files());
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let report_decl = declaration(&nodes, "report").core.id.clone();
    let report_file = file_node(&nodes, "src/report.rs");
    let lib_file = file_node(&nodes, "src/lib.rs");
    let artifact = artifact_node_id();

    let store = Foundation::store(world.storage().await);
    let policy = world.eligibility().await;
    let at = SnapshotPredicate::at(world.head().await);
    let offered_first: BTreeSet<NodeId> = enrichment_ready_snapshot(&store, &policy, &scope(), at)
        .await
        .expect("ready frontier")
        .candidates
        .into_iter()
        .flat_map(|c| c.dispatch.node_ids)
        .collect();
    assert!(
        !offered_first.contains(&report_decl),
        "`pub mod report;` was offered before `src/report.rs` carried a summary"
    );

    let order: BTreeMap<NodeId, u32> = world.drain(|n| format!("summary of {}", n.core.id)).await;
    for id in [&report_file, &report_decl, &lib_file, &artifact] {
        assert!(order.contains_key(id), "{id} was never offered");
    }

    let eligible: BTreeSet<NodeId> = world
        .nodes()
        .await
        .into_iter()
        .filter(|n| {
            matches!(
                policy.classify(&n.core).expect("classify"),
                Eligibility::Summarizable
            )
        })
        .map(|n| n.core.id)
        .collect();
    let unsummarised: Vec<&NodeId> = eligible
        .iter()
        .filter(|id| !order.contains_key(*id))
        .collect();
    assert!(
        unsummarised.is_empty(),
        "eligible nodes the frontier never offered: {unsummarised:?}"
    );

    let context = enrichment_context(&store, &policy, &scope(), &report_decl, at)
        .await
        .expect("context");
    let grounding: Vec<(&NodeId, Option<&str>)> = context
        .dependencies
        .iter()
        .map(|d| (&d.id, d.enrichment.as_ref().map(|e| e.summary.as_str())))
        .collect();
    let expected = format!("summary of {report_file}");
    assert_eq!(
        grounding,
        vec![(&report_file, Some(expected.as_str()))],
        "`pub mod report;` is grounded in its module file's summary"
    );
}
