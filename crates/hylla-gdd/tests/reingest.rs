//! Fast-tier (in-process libsql, no Docker) integration coverage for U5.2:
//! structural-only re-ingest from a real bage `EditResult`, and rename as a
//! versioned bulk transition — both driven end-to-end through
//! `LibsqlStorage::apply` so the assertions are against what actually landed
//! in storage, not just the pure `ChangeSet` builders.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::parser::Adapter;
use bage::region::hash_region;
use bage::session::Session;
use camino::Utf8PathBuf;
use futures::StreamExt as _;
use hylla_gdd::{RenamePlan, reingest_changeset, rename_changeset};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, HashHex, Locator,
    Node, NodeCore, NodeIdBuilder, Scope, Version, VersionWindow,
};
use hylla_storage_libsql::LibsqlStorage;

const GO_SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/foo", "main").unwrap()
}

fn locator_for(path: &str, src: &str, needle: &str) -> Locator {
    let start = src.find(needle).unwrap();
    let end = start + needle.len();
    Locator {
        file_path: Utf8PathBuf::from(path),
        start_byte: start as u64,
        end_byte: end as u64,
        start_line: 1,
        start_col: 0,
        end_line: 1,
        end_col: 0,
        region_hash: HashHex::parse(hash_region(src.as_bytes(), start, end)).unwrap(),
        file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
        file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
    }
}

async fn store() -> LibsqlStorage {
    let storage = LibsqlStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// The acceptance scenario: a real edit through `bage::session::Session`
/// produces a real `EditResult`; folding that through `reingest_changeset`
/// and applying it updates the node's locator in storage while leaving its
/// enrichment (summary) byte-for-byte untouched — proving the enrichment
/// pipeline was never fired for a structural-only edit.
#[tokio::test]
async fn edit_then_changed_range_reingest_updates_graph_and_leaves_summary_untouched() {
    let src_dir = tempfile::tempdir().unwrap();
    let wal_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("main.go")).unwrap();
    std::fs::write(&path, GO_SRC).unwrap();

    let artifact = artifact();
    let node_id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
    let scope = Scope::Artifact(artifact);
    let original = Node {
        core: NodeCore {
            id: node_id.clone(),
            scope: scope.clone(),
            kind: "code.Function".into(),
            name: "a".into(),
            locator: Some(locator_for(path.as_str(), GO_SRC, "func a() {}")),
            content: None,
        },
        version: VersionWindow::open(Version::new(1)),
        enrichment: Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 2,
            status: EnrichmentStatus::Enriched,
            summary: "a does the thing".to_string(),
        }),
    };

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![original.clone()],
            edges: Vec::new(),
        })
        .await
        .expect("seed original node");

    // A REAL edit, driven through bage's own two-phase protocol (same shape
    // `hylla_gdd::coordinator::Coordinator` uses), so `EditResult` is
    // genuine bage output, not hand-constructed.
    let session = Session::new(
        Box::new(Adapter::new()),
        Box::new(XxHasher),
        wal_dir.path().into(),
    );
    let region = hylla_gdd::resolve::locator_to_region(original.core.locator.as_ref().unwrap());
    let anchor = hylla_gdd::resolve::locator_to_anchor(original.core.locator.as_ref().unwrap());
    let edit = bage::region::Edit {
        region,
        new_text: "func a() { return }".to_string(),
    };
    let plan = session
        .prepare(&[edit], std::slice::from_ref(&anchor))
        .unwrap();
    let mut results = session.commit(&plan).unwrap();
    let edit_result = results.remove(0);

    let cs = reingest_changeset(scope.clone(), &original, &edit_result, Version::new(2))
        .expect("build reingest changeset");
    storage.apply(cs).await.expect("apply reingest");

    let updated = storage.get_node(&scope, &node_id).await.expect("get_node");

    assert_eq!(
        updated.enrichment, original.enrichment,
        "structural reingest must leave the summary/enrichment byte-for-byte untouched"
    );
    assert_eq!(updated.core.kind, original.core.kind);
    let updated_locator = updated.core.locator.expect("locator still present");
    let original_locator = original.core.locator.unwrap();
    assert_ne!(
        updated_locator.region_hash, original_locator.region_hash,
        "the edited region's hash must have changed"
    );
    assert_eq!(
        updated_locator.region_hash.as_str(),
        edit_result.new_region_hash
    );
    assert!(updated.version.is_open());
    assert_eq!(updated.version.version_start, Version::new(2));

    // The OLD (v1) row is still queryable historically — real time-travel,
    // not an overwrite.
    let historical = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope),
            as_of_version: Some(Version::new(1)),
            ..Default::default()
        })
        .next()
        .await
        .expect("historical row present")
        .expect("row decodes");
    assert_eq!(
        historical.core.locator.unwrap().region_hash,
        original_locator.region_hash
    );
}

/// The rename acceptance scenario: renaming a node migrates every edge that
/// touched it in the SAME atomic apply, and the renamed node's summary
/// (enrichment) survives the identity transition — no orphaned edges, no
/// lost summary.
#[tokio::test]
async fn rename_migrates_edges_and_keeps_summary_consistent_through_storage() {
    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());

    let old_id = NodeIdBuilder::new(&artifact)
        .segment("old.go/Widget")
        .build();
    let other_id = NodeIdBuilder::new(&artifact)
        .segment("util.go/Helper")
        .build();

    let old_node = Node {
        core: NodeCore {
            id: old_id.clone(),
            scope: scope.clone(),
            kind: "code.Struct".into(),
            name: "Widget".into(),
            locator: None,
            content: None,
        },
        version: VersionWindow::open(Version::new(1)),
        enrichment: Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "Widget is a struct".to_string(),
        }),
    };
    let other_node = Node {
        core: NodeCore {
            id: other_id.clone(),
            scope: scope.clone(),
            kind: "code.Function".into(),
            name: "Helper".into(),
            locator: None,
            content: None,
        },
        version: VersionWindow::open(Version::new(1)),
        enrichment: None,
    };
    let touching = Edge {
        from: other_id.clone(),
        to: old_id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("references".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.95,
        confidence_tier: ConfidenceTier::Extracted,
        version: VersionWindow::open(Version::new(1)),
    };

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![old_node.clone(), other_node],
            edges: vec![touching.clone()],
        })
        .await
        .expect("seed old node + edge");

    let new_id = NodeIdBuilder::new(&artifact)
        .segment("new.go/Widget")
        .build();
    let cs = rename_changeset(RenamePlan {
        scope: scope.clone(),
        old: old_node.clone(),
        new_id: new_id.clone(),
        next_version: Version::new(2),
        touching_edges: vec![touching.clone()],
    })
    .expect("build rename changeset");
    storage.apply(cs).await.expect("apply rename");

    // The old identity is no longer HEAD.
    let missing = storage.get_node(&scope, &old_id).await;
    assert!(missing.is_err(), "old identity must not be HEAD any more");

    // The new identity carries the summary forward untouched.
    let renamed = storage
        .get_node(&scope, &new_id)
        .await
        .expect("get renamed node");
    assert_eq!(
        renamed.enrichment, old_node.enrichment,
        "summary survives the rename"
    );
    assert_eq!(renamed.core.kind, old_node.core.kind);

    // Edges: exactly one open edge touching `new_id`, and NONE open still
    // touching the renamed-away `old_id` — no orphans.
    let live_edges: Vec<Edge> = storage
        .edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .map(|r| r.expect("edge row"))
        .collect()
        .await;

    assert!(
        live_edges
            .iter()
            .all(|e| e.from != old_id && e.to != old_id),
        "no live edge may still reference the renamed-away identity"
    );
    assert!(
        live_edges
            .iter()
            .any(|e| e.from == other_id && e.to == new_id),
        "the migrated edge must reference the new identity"
    );
}
