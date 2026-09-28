//! MIXED-BAND `apply_cas`: a committed close riding in the same Structural
//! batch as a working-band sibling.
//!
//! An aggregate over a heterogeneous batch cannot express a per-node property.
//! The batch's MAXIMUM `version_start` belongs to whichever sibling ranks
//! highest, so a working-band mint hides the committed close that actually
//! happened — and `top_k` filters the EMBEDDING window, never the node's, so
//! the closed identity resurfaces at HEAD.
//!
//! Runs against a REAL on-disk `LibsqlStorage`. Raw verification reads go
//! through a SECOND real libsql connection and use `count(node_id)` /
//! enumeration, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    CasExpectation, CasIntent, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex,
};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";

/// The legacy committed band-0 start the lens's counterexample used: real
/// corpora carry pre-GDD raw snapshots, and they are COMMITTED content.
const LEGACY_START: i64 = 7;

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, snapshot: Snapshot) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(a).segment(segment).build(),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: Some(Locator {
                file_path: String::from("src/lib.rs").into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
                region_hash: HashHex::parse(REGION_A).expect("region hash"),
                file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("raw hash"),
                file_norm_hash: HashHex::parse("eff696b098387009").expect("norm hash"),
            }),
            content: Some(format!("eligible content for {segment}")),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(snapshot),
        enrichment: None,
    }
}

fn changeset(a: &ArtifactRef, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope: Scope::Artifact(a.clone()),
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}

fn embedded_write(node: &Node) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node.core.id.clone(),
        facet: EmbeddingFacet::Content,
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

fn structural(target: &Node) -> CasExpectation {
    CasExpectation {
        node_id: target.core.id.clone(),
        expected_version_start: target.version.version_start,
        intent: CasIntent::Structural {
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        },
    }
}

async fn second_conn(path: &std::path::Path) -> libsql::Connection {
    let db = libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle");
    db.connect().expect("second connection")
}

/// Every `(version_start, version_end)` embedding window stored for `id`,
/// oldest first — the leak is an OPEN window carrying `None` where the
/// committing snapshot was required.
async fn embedding_windows(path: &std::path::Path, id: &NodeId) -> Vec<(i64, Option<i64>)> {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT version_start, version_end FROM node_embeddings
             WHERE node_id = ?1 ORDER BY version_start",
            libsql::params![id.as_str()],
        )
        .await
        .expect("embedding window query");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("window row") {
        out.push((
            row.get::<i64>(0).expect("version_start"),
            row.get::<Option<i64>>(1).expect("version_end"),
        ));
    }
    out
}

async fn total_embedding_rows(path: &std::path::Path) -> i64 {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query("SELECT count(node_id) FROM node_embeddings", ())
        .await
        .expect("embedding count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("total")
}

async fn open_node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            libsql::params![id.as_str()],
        )
        .await
        .expect("open node count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("open node count")
}

/// `top_k` at HEAD with `k` STRICTLY GREATER than the whole table's row count.
async fn head_hit_ids(
    storage: &LibsqlStorage,
    path: &std::path::Path,
    scope: &Scope,
) -> Vec<NodeId> {
    let total = total_embedding_rows(path).await;
    let k = NonZeroU32::new(u32::try_from(total).expect("total fits u32") + 8).expect("k");
    VectorIndex::top_k(storage, &probe_vec(), k, Some(scope))
        .await
        .expect("top_k")
        .into_iter()
        .map(|hit| hit.id)
        .collect()
}

async fn on_disk_store(path: &std::path::Path) -> LibsqlStorage {
    let storage = LibsqlStorage::open_local(path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// THE ORACLE. One Structural `apply_cas` batch closes a legacy committed node
/// `[7, committed(1))` AND mints a `working(1,1)` sibling. The committed close
/// happened, so its embedding window must close with it.
#[tokio::test]
async fn mixed_band_cas_retires_the_committed_close_behind_a_working_sibling() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("apply-cas-mixed-band.sqlite3");
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new("github.com/hylla-io/ev1-mixed", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let legacy = Snapshot::new(LEGACY_START);
    let c1 = Snapshot::committed(1).expect("c1");
    // Session band = max(head_committed_band, 1) = 1 while HEAD sits at the
    // legacy band-0 snapshot, so this is the ONLY working band the Structural
    // authority guard admits alongside a committed endpoint.
    let w1 = Snapshot::working(1, 1).expect("working(1,1)");

    let doomed = located_node(&a, "doomed", legacy);
    storage
        .apply(changeset(&a, vec![doomed.clone()]))
        .await
        .expect("apply legacy committed node");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&doomed)])
        .await
        .expect("apply embedding");
    assert_eq!(
        embedding_windows(&path, &doomed.core.id).await,
        vec![(LEGACY_START, None)],
        "embedding starts open at the legacy snapshot"
    );

    let mut closed = doomed.clone();
    closed.version = SnapshotWindow::open(legacy)
        .close(c1)
        .expect("closable window");
    let sibling = located_node(&a, "sibling", w1);
    let report = storage
        .apply_cas(changeset(&a, vec![closed, sibling]), structural(&doomed))
        .await
        .unwrap_or_else(|error| panic!("mixed-band Structural CAS failed: {error:?}"));
    assert_eq!(
        report.windows_closed, 1,
        "the legacy committed window closed"
    );

    assert_eq!(
        open_node_rows(&path, &doomed.core.id).await,
        0,
        "the closed node is absent at HEAD"
    );
    assert_eq!(
        embedding_windows(&path, &doomed.core.id).await,
        vec![(LEGACY_START, Some(c1.value()))],
        "LEAK: the embedding window must be CLOSED at the committing snapshot, \
         not left open because a working sibling out-ranked the committed close"
    );
    assert!(
        !head_hit_ids(&storage, &path, &scope)
            .await
            .contains(&doomed.core.id),
        "LEAK: top_k at HEAD returned the closed node {}",
        doomed.core.id.as_str()
    );
}

/// THE OVER-SWEEP GUARD. Same mixed shape, but the committed sibling is
/// restated OPEN at its own `version_start`, so the batch closes NOTHING in the
/// committed band. No committed close means no committed retirement: sweeping
/// anyway would hand the sweep this batch's working snapshot and abort a
/// legitimate GDD mint.
///
/// A Structural CAS cannot itself close a working row — `reject_working_clobber`
/// refuses it at the gate and again in the window close — so a working-band
/// close is unreachable from this route and this is the narrowest batch that
/// still carries working-band authority.
#[tokio::test]
async fn working_band_mint_with_no_committed_close_performs_no_retirement() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("apply-cas-working-only.sqlite3");
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new("github.com/hylla-io/ev1-working-only", "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let legacy = Snapshot::new(LEGACY_START);
    let w1 = Snapshot::working(1, 1).expect("working(1,1)");

    let keeper = located_node(&a, "keeper", legacy);
    storage
        .apply(changeset(&a, vec![keeper.clone()]))
        .await
        .expect("apply legacy committed node");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&keeper)])
        .await
        .expect("apply embedding");

    let sibling = located_node(&a, "sibling", w1);
    storage
        .apply_cas(
            changeset(&a, vec![keeper.clone(), sibling]),
            structural(&keeper),
        )
        .await
        .unwrap_or_else(|error| {
            panic!("working-band mint with no committed close must commit: {error:?}")
        });

    assert_eq!(
        open_node_rows(&path, &keeper.core.id).await,
        1,
        "the committed node stays open"
    );
    assert_eq!(
        embedding_windows(&path, &keeper.core.id).await,
        vec![(LEGACY_START, None)],
        "OVER-SWEEP: a live embedding window was retired by a batch that closed no committed window"
    );
    assert!(
        head_hit_ids(&storage, &path, &scope)
            .await
            .contains(&keeper.core.id),
        "OVER-SWEEP: top_k at HEAD lost the live node {}",
        keeper.core.id.as_str()
    );
}
