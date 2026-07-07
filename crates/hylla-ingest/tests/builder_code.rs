//! Fast integration tier (SPEC "fast" = in-process libsql, real bage parse,
//! and real-data fixtures, no Docker): [`hylla_ingest::builder::code`]
//! against a REAL [`TursoStorage`] backing the store-backed slot registry.
//!
//! This is the acceptance test for U2.3 (`docs/MVP_BUILD_PLAN.md`): a
//! renamed declaration re-ingest keeps its primary ID stable, mints a
//! `renamed-to` alias edge, and does not orphan a summary attached to the
//! prior version's row.

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_ingest::builder::{CodeBuilder, NodeLookup};
use hylla_ingest::parser::FileParser;
use hylla_model::{
    ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, Node, NodeId, NodeQuery, Scope, Version,
};
use hylla_storage_turso::{TursoError, TursoStorage};
use tempfile::TempDir;

/// Adapts [`TursoStorage::get_node`] (which errors on a missing row) to the
/// `Option`-returning [`NodeLookup`] port `hylla-ingest`'s registry depends
/// on — the real in-process-libsql implementor this crate's production code
/// never references directly (see `hylla_ingest::builder::registry`'s
/// module doc for why).
struct StoreReader<'a>(&'a TursoStorage);

#[async_trait::async_trait]
impl NodeLookup for StoreReader<'_> {
    type Error = TursoError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, TursoError> {
        match self.0.get_node(scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(TursoError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

async fn store() -> TursoStorage {
    let storage = TursoStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

fn write_fixture(dir: &TempDir, content: &str) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("lib.rs")).expect("utf8 path");
    std::fs::write(&path, content).expect("write fixture");
    path
}

/// The primary node id `CodeBuilder` mints for the top-level `fn foo`
/// declaration in `lib.rs`, under `artifact`.
fn foo_decl_id(nodes: &[Node]) -> NodeId {
    nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "foo")
        .expect("foo decl node present")
        .core
        .id
        .clone()
}

#[tokio::test]
async fn builder_code_rename_reingest_keeps_the_primary_id_mints_an_alias_edge_and_preserves_history()
 {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    // Version 1: `fn foo`.
    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let reader = StoreReader(&storage);
    let out_v1 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let primary_id = foo_decl_id(&out_v1.nodes);

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // Attach a summary to the v1 row directly (simulating the enrichment
    // pipeline), re-applied at the SAME version_start so it updates the
    // still-open v1 row in place rather than opening a new window.
    let mut enriched = storage.get_node(&scope, &primary_id).await.unwrap();
    enriched.enrichment = Some(Enrichment {
        algo_provenance: "summarize@0.1.0".into(),
        algo_version: "v1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: EnrichmentStatus::Enriched,
    });
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![enriched],
            edges: Vec::new(),
        })
        .await
        .expect("attach summary");

    // Version 2: the SAME top-level function, renamed `foo` -> `bar`.
    let path_v2 = write_fixture(&dir, "fn bar() -> i32 {\n    1\n}\n");
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(2), &parsed_v2)
        .await
        .expect("build v2");

    // The primary id must be UNCHANGED (`foo`-derived), never `bar`-derived.
    let renamed_primary = out_v2
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item")
        .expect("renamed decl node present")
        .core
        .id
        .clone();
    assert_eq!(
        renamed_primary, primary_id,
        "the primary id must stay anchored to the FIRST-encountered slug across a rename"
    );

    // Exactly one `renamed-to` alias edge, from the stable primary id.
    let alias_edges: Vec<_> = out_v2
        .edges
        .iter()
        .filter(|e| e.kind.as_str() == "renamed-to")
        .collect();
    assert_eq!(
        alias_edges.len(),
        1,
        "expected exactly one rename alias edge"
    );
    assert_eq!(alias_edges[0].from, primary_id);
    assert_ne!(
        alias_edges[0].to, primary_id,
        "alias target is the NEW name-derived id, distinct from the stable primary id"
    );

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");

    // The OLD (stable) id still resolves at HEAD, now showing the new name.
    let head = storage
        .get_node(&scope, &primary_id)
        .await
        .expect("old id still resolves at head");
    assert_eq!(head.core.name.as_str(), "bar");
    assert_eq!(
        head.enrichment, None,
        "a fresh structural re-ingest never fabricates enrichment state"
    );

    // The renamed-to alias edge is present in storage too.
    let mut edges: Vec<_> = storage
        .edges(hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec!["renamed-to".into()],
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert_eq!(edges.len(), 1);
    assert_eq!(edges.remove(0).from, primary_id);

    // The v1 summary was NOT orphaned: it is still reachable under the
    // SAME id via the closed historical window `apply()` left behind.
    let mut historical: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope),
            as_of_version: Some(Version::new(1)),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    let historical_primary = historical
        .iter()
        .position(|n| n.core.id == primary_id)
        .expect("primary id present in v1 history");
    let historical_primary = historical.remove(historical_primary);
    assert_eq!(historical_primary.core.name.as_str(), "foo");
    assert!(
        historical_primary.enrichment.is_some(),
        "the summary attached under the primary id must still be reachable via as_of_version(1)"
    );
}

#[tokio::test]
async fn builder_code_stable_reingest_of_an_unrenamed_decl_keeps_the_same_id_and_mints_no_alias_edge()
 {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/stable", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed = FileParser::new().parse_file(&path).unwrap();

    let out_v1 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(1), &parsed)
        .await
        .unwrap();
    let id_v1 = foo_decl_id(&out_v1.nodes);
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .unwrap();

    // Re-ingest the SAME (unchanged) source at a later version.
    let out_v2 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(2), &parsed)
        .await
        .unwrap();
    let id_v2 = foo_decl_id(&out_v2.nodes);

    assert_eq!(id_v1, id_v2, "an unrenamed decl keeps the same id");
    assert!(
        out_v2.edges.iter().all(|e| e.kind.as_str() != "renamed-to"),
        "no rename alias edge is minted when nothing was renamed"
    );
}

/// Containment + import-edge acceptance: a nested `impl` method is
/// `contains`-linked from the `impl` block (not the file), and a Rust `use`
/// statement mints an `INFERRED` `imports` edge from the file node.
#[tokio::test]
async fn builder_code_containment_and_import_edges_are_built_with_the_right_provenance() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/edges", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    let path = write_fixture(
        &dir,
        "use std::collections::HashMap;\n\nimpl Foo {\n    fn method(&self) {}\n}\n",
    );
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(1), &parsed)
        .await
        .unwrap();

    let impl_id = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.impl_item")
        .expect("impl node present")
        .core
        .id
        .clone();
    let method_id = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item")
        .expect("method node present")
        .core
        .id
        .clone();

    let contains = out
        .edges
        .iter()
        .find(|e| e.kind.as_str() == "contains" && e.to == method_id)
        .expect("contains edge from the impl block to its method");
    assert_eq!(contains.from, impl_id);
    assert_eq!(
        contains.confidence_tier,
        hylla_model::ConfidenceTier::Extracted
    );

    let import = out
        .edges
        .iter()
        .find(|e| e.kind.as_str() == "imports")
        .expect("an imports edge for the use_declaration");
    assert_eq!(
        import.confidence_tier,
        hylla_model::ConfidenceTier::Inferred,
        "LSP-deferred ruling: import edges are tagged INFERRED"
    );
}

/// Regression for the QA-reported blocker: inserting a brand-new same-kind
/// sibling declaration ABOVE two byte-for-byte-unchanged siblings must NOT
/// misattribute either unchanged decl's identity to the new one, must NOT
/// produce a duplicate/colliding `NodeId`, and must NOT mint a fabricated
/// `renamed-to` edge for either untouched decl. v1 = `fn foo(){1}\nfn
/// bar(){2}`; v2 = `fn baz(){3}\nfn foo(){1}\nfn bar(){2}` (`baz` inserted
/// above `foo`/`bar`, which are unchanged — not renamed).
#[tokio::test]
async fn builder_code_sibling_insertion_above_unchanged_decls_does_not_misattribute_identity() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/insert-sibling", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();
    let reader = StoreReader(&storage);

    // Version 1: `foo` then `bar`, both top-level.
    let path = write_fixture(
        &dir,
        "fn foo() -> i32 {\n    1\n}\nfn bar() -> i32 {\n    2\n}\n",
    );
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let foo_id_v1 = foo_decl_id(&out_v1.nodes);
    let bar_id_v1 = out_v1
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "bar")
        .expect("bar decl node present")
        .core
        .id
        .clone();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // Version 2: `baz` inserted ABOVE `foo`/`bar` — `foo` and `bar` are
    // byte-for-byte unchanged, not renamed.
    let path_v2 = write_fixture(
        &dir,
        "fn baz() -> i32 {\n    3\n}\nfn foo() -> i32 {\n    1\n}\nfn bar() -> i32 {\n    2\n}\n",
    );
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&reader)
        .build_file(&artifact, Version::new(2), &parsed_v2)
        .await
        .expect("build v2 — must not error on a resolution collision");

    // No duplicate/colliding NodeIds across the whole v2 BuildOutput.
    let decl_nodes: Vec<_> = out_v2
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .collect();
    assert_eq!(decl_nodes.len(), 3, "baz, foo, bar decl nodes total");
    let unique_ids: std::collections::HashSet<_> =
        decl_nodes.iter().map(|n| n.core.id.clone()).collect();
    assert_eq!(
        unique_ids.len(),
        3,
        "every decl node must resolve a DISTINCT primary id"
    );

    // `foo` and `bar` keep their v1 ids unchanged; `baz` is a fresh id
    // distinct from both (never inherits `foo`'s prior identity).
    let foo_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "foo")
        .expect("foo decl still resolves as foo")
        .core
        .id
        .clone();
    let bar_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "bar")
        .expect("bar decl still resolves as bar")
        .core
        .id
        .clone();
    let baz_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "baz")
        .expect("baz decl present")
        .core
        .id
        .clone();
    assert_eq!(foo_id_v2, foo_id_v1, "unchanged foo keeps its v1 id");
    assert_eq!(bar_id_v2, bar_id_v1, "unchanged bar keeps its v1 id");
    assert_ne!(baz_id_v2, foo_id_v1, "baz must NOT inherit foo's id");
    assert_ne!(baz_id_v2, bar_id_v1, "baz must NOT inherit bar's id");

    // No fabricated `renamed-to` edges: nothing was actually renamed.
    assert!(
        out_v2.edges.iter().all(|e| e.kind.as_str() != "renamed-to"),
        "inserting an unrelated new sibling must never mint a rename alias edge"
    );

    // Applying v2 to storage must not fail on an id collision either.
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");

    let head_foo = storage
        .get_node(&scope, &foo_id_v1)
        .await
        .expect("foo's stable id still resolves at head");
    assert_eq!(head_foo.core.name.as_str(), "foo");
    let head_bar = storage
        .get_node(&scope, &bar_id_v1)
        .await
        .expect("bar's stable id still resolves at head");
    assert_eq!(head_bar.core.name.as_str(), "bar");
}
