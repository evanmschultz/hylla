//! Fast-tier (in-process SQLite, no Docker) integration coverage for U5.2:
//! structural-only re-ingest from a real bage `EditResult`, and rename as a
//! versioned bulk transition — both driven end-to-end through
//! `SqliteStorage::apply` so the assertions are against what actually landed
//! in storage, not just the pure `ChangeSet` builders.

use bage::hashing::{XxHasher, norm_hash, raw_hash};
use bage::parser::Adapter;
use bage::region::hash_region;
use bage::session::Session;
use camino::Utf8PathBuf;
use futures::StreamExt as _;
use hylla_gdd::{
    RenamePlan, reingest_changeset, reingest_intersection_changeset, rename_changeset,
};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, HashHex, Locator,
    Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use hylla_storage_sqlite::SqliteStorage;

const GO_SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";

fn position(snapshot: i64) -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 17 + snapshot,
            draft: true,
        },
        git: Some(snapshot - 1),
        snapshot: snapshot.try_into().unwrap(),
    }
}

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

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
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
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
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
            position: position(1),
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

    let cs = reingest_changeset(
        scope.clone(),
        &original,
        &edit_result,
        Snapshot::new(2),
        position(2),
        true,
    )
    .expect("build reingest changeset");
    cs.validate()
        .expect("committed axes match the explicit position");
    storage.apply(cs).await.expect("apply reingest");

    let updated = storage.get_node(&scope, &node_id).await.expect("get_node");

    assert_eq!(
        updated.enrichment, original.enrichment,
        "structural reingest must leave the summary/enrichment byte-for-byte untouched"
    );
    assert_eq!(updated.core.kind, original.core.kind);
    assert_eq!(
        updated.axes,
        hylla_model::AxisWindows::open(position(2)).unwrap()
    );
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
    assert_eq!(updated.version.version_start, Snapshot::new(2));

    // The OLD (v1) row is still queryable historically — real time-travel,
    // not an overwrite.
    let historical = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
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
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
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
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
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
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
    };

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            position: position(1),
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
        next_version: Snapshot::new(2),
        position: position(2),
        scope_has_git: true,
        touching_edges: vec![touching.clone()],
    })
    .expect("build rename changeset");
    cs.validate()
        .expect("committed axes match the explicit position");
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
    assert_eq!(
        renamed.axes,
        hylla_model::AxisWindows::open(position(2)).unwrap()
    );
    let retired = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..Default::default()
        })
        .map(|row| row.expect("historical node"))
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .find(|node| node.core.id == old_id)
        .expect("renamed-away row remains in history");
    assert_eq!(
        retired.axes,
        old_node.axes.close(position(2), true).unwrap()
    );
    let retired_edges = storage
        .edges(hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..Default::default()
        })
        .map(|row| row.expect("historical edge"))
        .collect::<Vec<_>>()
        .await;
    assert_eq!(retired_edges.len(), 1);
    assert_eq!(
        retired_edges[0].axes,
        touching.axes.close(position(2), true).unwrap()
    );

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
    assert_eq!(live_edges.len(), 1);
    assert_eq!(
        live_edges[0].axes,
        hylla_model::AxisWindows::open(position(2)).unwrap()
    );
}

/// Drives one real bage edit of `node`'s region on the live `path`, returning
/// the genuine `EditResult` (same two-phase protocol the Coordinator uses).
fn bage_edit(locator: &Locator, new_text: &str) -> bage::region::EditResult {
    let wal = tempfile::tempdir().unwrap();
    let session = Session::new(
        Box::new(Adapter::new()),
        Box::new(XxHasher),
        wal.path().into(),
    );
    let plan = session
        .prepare(
            &[bage::region::Edit {
                region: hylla_gdd::resolve::locator_to_region(locator),
                new_text: new_text.to_string(),
            }],
            std::slice::from_ref(&hylla_gdd::resolve::locator_to_anchor(locator)),
        )
        .unwrap();
    session.commit(&plan).unwrap().remove(0)
}

/// G3 acceptance (end-to-end, real bage + in-process SQLite): a multi-decl
/// file with graph nodes for `func a` and `func b`. Editing `a` (grows it)
/// must, in the SAME re-ingest, (1) refresh sibling `b`'s denormalized
/// `file_raw_hash` to the LIVE file's bytes and (2) shift b's byte offsets, so
/// a SECOND edit on `b` resolves `Exact` (lands at b's stored offset), not
/// `Shifted` off a stale hash/offset.
#[tokio::test]
async fn intersection_reingest_keeps_siblings_exact_after_an_edit() {
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("main.go")).unwrap();
    std::fs::write(&path, GO_SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let a_id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
    let b_id = NodeIdBuilder::new(&artifact).segment("main.go/b").build();

    let mk = |id: NodeId, needle: &str| Node {
        core: NodeCore {
            id,
            scope: scope.clone(),
            kind: "code.Function".into(),
            name: needle.into(),
            locator: Some(locator_for(path.as_str(), GO_SRC, needle)),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
        enrichment: None,
    };

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            position: position(1),
            evict_file_paths: Vec::new(),
            nodes: vec![
                mk(a_id.clone(), "func a() {}"),
                mk(b_id.clone(), "func b() {}"),
            ],
            edges: Vec::new(),
        })
        .await
        .expect("seed a + b");

    // Edit `a` on the live file → real EditResult, then intersection re-ingest.
    let a_loc = storage
        .get_node(&scope, &a_id)
        .await
        .unwrap()
        .core
        .locator
        .unwrap();
    let edit = bage_edit(&a_loc, "func a() { return }");

    let file_nodes: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(path.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("row"))
        .collect()
        .await;
    let post = std::fs::read(&path).expect("live post-edit bytes");
    let cs = reingest_intersection_changeset(
        scope.clone(),
        &a_id,
        &file_nodes,
        &edit,
        &post,
        Snapshot::new(2),
        position(2),
        true,
    )
    .expect("intersection changeset");
    storage
        .apply(cs)
        .await
        .expect("apply intersection reingest");

    // (1) Sibling b's stored file_raw_hash now matches the LIVE file bytes.
    let live = std::fs::read(&path).unwrap();
    let live_raw = raw_hash(&XxHasher, &live);
    let b_after = storage.get_node(&scope, &b_id).await.unwrap();
    let b_loc = b_after.core.locator.clone().unwrap();
    assert_eq!(
        b_loc.file_raw_hash.as_str(),
        live_raw,
        "sibling file_raw_hash must match live bytes post-edit"
    );
    assert_eq!(b_after.version.version_start, Snapshot::new(2));

    // (2) A second edit on b resolves Exact — it lands at b's STORED offset
    // (Shifted resolution would land at a different offset than stored).
    let edit_b = bage_edit(&b_loc, "func b() { return }");
    assert_eq!(
        edit_b.changed_start, b_loc.start_byte as usize,
        "second edit resolves Exact at b's stored offset, not Shifted"
    );
    let live2 = std::fs::read_to_string(&path).unwrap();
    assert!(live2.contains("func a() { return }"), "{live2}");
    assert!(live2.contains("func b() { return }"), "{live2}");
}

/// Builds one open-at-v1 node over `src`'s `[s, e)` span for the QA fixtures
/// below — locator hashes grounded in the real pre-edit bytes.
fn qa_node(
    artifact: &ArtifactRef,
    path: &Utf8PathBuf,
    src: &str,
    seg: &str,
    kind: &str,
    name: &str,
    (s, e): (usize, usize),
) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(seg).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: name.into(),
            locator: Some(Locator {
                file_path: path.clone(),
                start_byte: s as u64,
                end_byte: e as u64,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 0,
                region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
            }),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
        enrichment: None,
    }
}

/// G3-R2 residual acceptance (independent QA repro, REAL bage Session edit +
/// in-process SQLite — no hand-built `EditResult`): `struct S; impl S {..}`,
/// a whole-file edit DELETES `struct S`. At HEAD the struct node's window is
/// CLOSED at next_version (name-only matching used to refresh it onto the
/// impl's span), the impl node is refreshed from live post-edit bytes, and no
/// two open rows share a span.
#[tokio::test]
async fn qa_deleting_struct_closes_window_at_head_with_no_duplicate_spans() {
    const RS_SRC: &str = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, RS_SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let file_node = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, RS_SRC.len()),
    );
    let st = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs/S",
        "code.struct_item",
        "S",
        (0, "struct S;".len()),
    );
    let imp = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs/impl",
        "code.impl_item",
        "S",
        (
            RS_SRC.find("impl S").unwrap(),
            RS_SRC.rfind('}').unwrap() + 1,
        ),
    );
    let (file_id, st_id, imp_id) = (
        file_node.core.id.clone(),
        st.core.id.clone(),
        imp.core.id.clone(),
    );

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            position: position(1),
            evict_file_paths: Vec::new(),
            nodes: vec![file_node.clone(), st, imp],
            edges: Vec::new(),
        })
        .await
        .expect("seed file + struct + impl");

    // REAL whole-file bage edit that deletes `struct S;` — impl survives.
    let post_text = RS_SRC.replacen("struct S;\n\n", "", 1);
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), &post_text);
    let post = std::fs::read(&path).expect("live post-edit bytes");
    assert_eq!(post, post_text.as_bytes(), "bage committed the deletion");

    let file_nodes: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(path.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("row"))
        .collect()
        .await;
    let cs = reingest_intersection_changeset(
        scope.clone(),
        &file_id,
        &file_nodes,
        &edit,
        &post,
        Snapshot::new(2),
        position(2),
        true,
    )
    .expect("intersection fold");
    cs.validate()
        .expect("committed axes match the explicit position");
    storage.apply(cs).await.expect("apply intersection");

    // Struct node: gone at HEAD, window closed at v2, v1 row still queryable.
    assert!(
        storage.get_node(&scope, &st_id).await.is_err(),
        "deleted struct must not be HEAD"
    );
    let closed = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            file_path: Some(path.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("row"))
        .collect::<Vec<Node>>()
        .await
        .into_iter()
        .find(|n| n.core.id == st_id)
        .expect("struct row visible as_of v1");
    assert_eq!(
        closed.version.version_end,
        Some(Snapshot::new(2)),
        "struct window CLOSED at next_version"
    );

    // Impl node: open at HEAD, span + hash grounded in live post-edit bytes.
    let imp_after = storage.get_node(&scope, &imp_id).await.expect("impl HEAD");
    assert!(imp_after.version.is_open());
    assert_eq!(
        imp_after.axes,
        hylla_model::AxisWindows::open(position(2)).unwrap()
    );
    assert_eq!(
        closed.axes,
        hylla_model::AxisWindows::open(position(1))
            .unwrap()
            .close(position(2), true)
            .unwrap(),
        "retirement keeps birth coordinates and closes all corpus axes"
    );
    let li = imp_after.core.locator.as_ref().unwrap();
    assert_eq!(li.start_byte, post_text.find("impl S").unwrap() as u64);
    assert_eq!(
        li.region_hash.as_str(),
        hash_region(&post, li.start_byte as usize, li.end_byte as usize),
        "impl refreshed from live bytes, not the dead struct's span"
    );

    // HEAD invariant: one open row per identity, no two open rows share a span.
    let head: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(path.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("row"))
        .collect()
        .await;
    let mut spans: Vec<(u64, u64)> = head
        .iter()
        .map(|n| {
            let l = n.core.locator.as_ref().unwrap();
            (l.start_byte, l.end_byte)
        })
        .collect();
    let mut ids: Vec<String> = head.iter().map(|n| n.core.id.to_string()).collect();
    let (span_count, id_count) = (spans.len(), ids.len());
    spans.sort_unstable();
    spans.dedup();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(spans.len(), span_count, "no two open rows share a span");
    assert_eq!(ids.len(), id_count, "one open row per identity");
}

/// G3-R2 residual falsification (same-name SAME-kind collision): two
/// `function_item` declarations both named `m` (an impl method and a free fn)
/// survive a whole-file edit. The contained fold must fail loud with
/// [`hylla_gdd::ReingestError::AmbiguousContained`] `count: 2` — never pick
/// one silently.
#[tokio::test]
async fn qa_two_same_kind_same_name_survivors_fail_loud() {
    const RS_SRC: &str =
        "impl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n\nfn m() -> i32 {\n    2\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, RS_SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let file_node = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, RS_SRC.len()),
    );
    let method = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs/impl/m",
        "code.function_item",
        "m",
        (
            RS_SRC.find("fn m(&self)").unwrap(),
            RS_SRC.find("\n    }").unwrap() + "\n    }".len(),
        ),
    );
    let file_id = file_node.core.id.clone();

    // Whole-file edit that keeps BOTH `m` declarations alive.
    let post_text = RS_SRC.replacen("1\n", "3\n", 1);
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), &post_text);
    let post = std::fs::read(&path).unwrap();

    let err = reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, method],
        &edit,
        &post,
        Snapshot::new(2),
        position(2),
        true,
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            hylla_gdd::ReingestError::AmbiguousContained { count: 2, .. }
        ),
        "{err}"
    );
}

/// G3-R2 terminal regression (cross-scope same-name same-kind DELETION):
/// an impl method `m` and a free fn `m` both exist; the edit deletes the
/// METHOD. The surviving free `m` is a same-(name, kind) candidate for the
/// dead method node — the old scope-blind key silently refreshed the dead
/// method onto the free fn's span (duplicate-span open rows at HEAD, the
/// exact G3-R2 bug class one scope deeper). The fully-qualified
/// (scope-chain, name, kind) key + cross-node contention (the free node
/// owns its verbatim-surviving block by content hash) must CLOSE the dead
/// method and refresh ONLY the free fn.
#[tokio::test]
async fn qa_cross_scope_deletion_must_not_refresh_onto_the_other_scopes_decl() {
    const RS_SRC: &str =
        "impl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n\nfn m() -> i32 {\n    2\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, RS_SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let file_node = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs",
        "code.source_file",
        "lib.rs",
        (0, RS_SRC.len()),
    );
    let method = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs/impl/m",
        "code.function_item",
        "m",
        (
            RS_SRC.find("fn m(&self)").unwrap(),
            RS_SRC.find("\n    }").unwrap() + "\n    }".len(),
        ),
    );
    let free = qa_node(
        &artifact,
        &path,
        RS_SRC,
        "lib.rs/m",
        "code.function_item",
        "m",
        (RS_SRC.find("fn m() -> i32").unwrap(), RS_SRC.len() - 1),
    );
    let (file_id, method_id, free_id) = (
        file_node.core.id.clone(),
        method.core.id.clone(),
        free.core.id.clone(),
    );

    // Whole-file edit deleting ONLY the method — the free fn survives.
    let post_text = RS_SRC.replacen(
        "impl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}",
        "impl S {}",
        1,
    );
    let edit = bage_edit(file_node.core.locator.as_ref().unwrap(), &post_text);
    let post = std::fs::read(&path).unwrap();

    let cs = reingest_intersection_changeset(
        scope,
        &file_id,
        &[file_node, method, free],
        &edit,
        &post,
        Snapshot::new(2),
        position(2),
        true,
    )
    .expect("scope-aware fold resolves the cross-scope deletion, no loud arm needed");

    let out_method = cs
        .nodes
        .iter()
        .find(|n| n.core.id == method_id)
        .expect("method row present");
    assert!(
        !out_method.version.is_open(),
        "deleted method must CLOSE, not refresh onto the free fn's span"
    );
    assert_eq!(out_method.version.version_end, Some(Snapshot::new(2)));
    let out_free = cs.nodes.iter().find(|n| n.core.id == free_id).unwrap();
    assert!(out_free.version.is_open(), "free fn survives");
    let lf = out_free.core.locator.as_ref().unwrap();
    assert_eq!(
        lf.start_byte,
        post_text.find("fn m() -> i32").unwrap() as u64,
        "free fn refreshed to its live post-edit span"
    );
    let open_spans: Vec<(u64, u64)> = cs
        .nodes
        .iter()
        .filter(|n| n.version.is_open())
        .map(|n| {
            let l = n.core.locator.as_ref().unwrap();
            (l.start_byte, l.end_byte)
        })
        .collect();
    let mut deduped = open_spans.clone();
    deduped.sort_unstable();
    deduped.dedup();
    assert_eq!(
        deduped.len(),
        open_spans.len(),
        "no two open rows share a span: {open_spans:?}"
    );
}

/// G3-R1/G5-2 acceptance (end-to-end, REAL nested decls: bage Coordinator +
/// in-process SQLite): a Rust `impl` block (outer) containing a method
/// (inner). Editing the INNER method must recompute the ENCLOSING outer
/// node's `region_hash` from the live post-edit bytes — so a SECOND
/// `apply_edit` on the OUTER node resolves `Exact` and lands, where the old
/// stale-hash carry-over made bage hard-reject a legitimate edit.
#[tokio::test]
async fn enclosing_node_stays_editable_after_an_inner_edit() {
    const RS_SRC: &str = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
    let src_dir = tempfile::tempdir().unwrap();
    let wal_dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(src_dir.path().join("lib.rs")).unwrap();
    std::fs::write(&path, RS_SRC).unwrap();

    let artifact = artifact();
    let scope = Scope::Artifact(artifact.clone());
    let outer_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
    let inner_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();

    let outer_span = (
        RS_SRC.find("impl S").unwrap(),
        RS_SRC.rfind('}').unwrap() + 1,
    );
    let inner_span = (
        RS_SRC.find("fn m").unwrap(),
        RS_SRC.find("\n    }").unwrap() + "\n    }".len(),
    );
    let mk = |id: NodeId, kind: &str, name: &str, (s, e): (usize, usize)| Node {
        core: NodeCore {
            id,
            scope: scope.clone(),
            kind: kind.into(),
            name: name.into(),
            locator: Some(Locator {
                file_path: path.clone(),
                start_byte: s as u64,
                end_byte: e as u64,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 0,
                region_hash: HashHex::parse(hash_region(RS_SRC.as_bytes(), s, e)).unwrap(),
                file_raw_hash: HashHex::parse(raw_hash(&XxHasher, RS_SRC.as_bytes())).unwrap(),
                file_norm_hash: HashHex::parse(norm_hash(&XxHasher, RS_SRC.as_bytes())).unwrap(),
            }),
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(1)),
        axes: hylla_model::AxisWindows::open(position(1)).unwrap(),
        enrichment: None,
    };

    let storage = store().await;
    storage
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            position: position(1),
            evict_file_paths: Vec::new(),
            nodes: vec![
                mk(outer_id.clone(), "code.impl_item", "S", outer_span),
                mk(inner_id.clone(), "code.function_item", "m", inner_span),
            ],
            edges: Vec::new(),
        })
        .await
        .expect("seed outer + inner");

    let coordinator = hylla_gdd::Coordinator::new(wal_dir.path().to_path_buf());

    // Edit the INNER method through the real coordinator.
    let inner_node = storage.get_node(&scope, &inner_id).await.unwrap();
    let mut resolver = hylla_gdd::resolve::InMemoryLocatorResolver::new();
    resolver.insert(inner_id.clone(), inner_node.core.locator.clone().unwrap());
    let applied = coordinator
        .apply_edit(
            &resolver,
            &inner_id,
            "fn m(&self) -> i32 {\n        2\n    }",
        )
        .expect("inner edit lands");

    // Fold the intersection: outer is ENCLOSING → recomputed region_hash.
    let file_nodes: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(path.clone()),
            ..Default::default()
        })
        .map(|r| r.expect("row"))
        .collect()
        .await;
    let cs = reingest_intersection_changeset(
        scope.clone(),
        &inner_id,
        &file_nodes,
        &applied.result,
        &applied.post_bytes,
        Snapshot::new(2),
        position(2),
        true,
    )
    .expect("intersection fold with an enclosing ancestor succeeds");
    cs.validate()
        .expect("committed axes match the explicit position");
    storage.apply(cs).await.expect("apply intersection");

    // The stored outer hash now fingerprints the LIVE post-edit outer bytes.
    let outer_after = storage.get_node(&scope, &outer_id).await.unwrap();
    let outer_loc = outer_after.core.locator.clone().unwrap();
    let live = std::fs::read(&path).unwrap();
    assert_eq!(
        outer_loc.region_hash.as_str(),
        hash_region(
            &live,
            outer_loc.start_byte as usize,
            outer_loc.end_byte as usize
        ),
        "enclosing region_hash recomputed from live post-edit bytes"
    );

    // THE regression: a second edit on the OUTER node resolves Exact and
    // LANDS (the stale carry-over hash used to hard-reject here).
    let mut resolver2 = hylla_gdd::resolve::InMemoryLocatorResolver::new();
    resolver2.insert(outer_id.clone(), outer_loc.clone());
    let applied2 = coordinator
        .apply_edit(
            &resolver2,
            &outer_id,
            "impl S {\n    fn m(&self) -> i32 {\n        3\n    }\n}",
        )
        .expect("outer edit resolves Exact off the recomputed hash");
    assert_eq!(
        applied2.result.changed_start, outer_loc.start_byte as usize,
        "outer edit landed Exact at its stored offset"
    );
    let live2 = std::fs::read_to_string(&path).unwrap();
    assert!(live2.contains("        3"), "{live2}");
}
