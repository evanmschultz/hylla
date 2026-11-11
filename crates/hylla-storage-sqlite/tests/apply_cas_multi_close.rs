//! MULTI-CLOSE `apply_cas`: ONE Structural batch closing TWO committed node
//! windows at DIFFERENT snapshots.
//!
//! A retirement endpoint is a PER-NODE fact, so no scalar derived from the
//! batch can express it: whichever single value the sweep is handed is wrong
//! for every node that did not close there, and the earlier-closed identity
//! stays vector-visible across the gap between the two closes.
//!
//! The two endpoints are asserted SEPARATELY and EXACTLY. An assertion that
//! only checks both rows are closed is satisfied by one shared endpoint, which
//! is why the property survived earlier repairs.
//!
//! Runs against a REAL on-disk `SqliteStorage`. Raw verification reads go
//! through a SECOND real SQLite connection and use `count(node_id)` /
//! enumeration, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    CasExpectation, CasIntent, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, VectorIndex,
};
use hylla_storage_sqlite::SqliteStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";

/// Legacy committed band-0 starts: real corpora carry pre-GDD raw snapshots,
/// and they keep HEAD's committed band at 0, which is the only band that admits
/// a `working(1,1)` sibling in the same Structural batch.
const ALPHA_START: i64 = 7;
const BETA_START: i64 = 5;

/// A band-0 close endpoint: the working-sibling shape cannot carry a committed
/// close above the session base, so the earlier of its two endpoints is legacy.
const LEGACY_CLOSE: i64 = 9;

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
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(snapshot),
        enrichment: None,
    }
}

fn changeset(a: &ArtifactRef, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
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

fn second_conn(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("second connection")
}

/// Every `(version_start, version_end)` embedding window stored for `id`,
/// oldest first — the endpoint is the whole subject, so it is read verbatim.
async fn embedding_windows(path: &std::path::Path, id: &NodeId) -> Vec<(i64, Option<i64>)> {
    let conn = second_conn(path);
    let mut stmt = conn
        .prepare(
            "SELECT version_start, version_end FROM node_embeddings
             WHERE node_id = ?1 ORDER BY version_start",
        )
        .expect("embedding window query");
    stmt.query_map([id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("embedding window rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("window row")
}

async fn total_embedding_rows(path: &std::path::Path) -> i64 {
    second_conn(path)
        .query_row("SELECT count(node_id) FROM node_embeddings", [], |row| {
            row.get(0)
        })
        .expect("total")
}

async fn open_node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    second_conn(path)
        .query_row(
            "SELECT count(node_id) FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            [id.as_str()],
            |row| row.get(0),
        )
        .expect("open node count")
}

/// `top_k` at HEAD with `k` STRICTLY GREATER than the whole table's row count.
async fn head_hit_ids(
    storage: &SqliteStorage,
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

async fn on_disk_store(path: &std::path::Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Seeds two embedded committed nodes, closes them in ONE Structural CAS batch
/// at the DIFFERENT snapshots `alpha_close`/`beta_close` beside `extra`, and
/// asserts each embedding window carries ITS OWN node's endpoint.
///
/// `reversed` flips the batch node order: the batch is a set, so an endpoint
/// that depends on position is a defect this exercises rather than assumes.
async fn multi_close_retires_each_at_its_own_endpoint(
    db_file: &str,
    artifact: &str,
    alpha_close: Snapshot,
    beta_close: Snapshot,
    extra: Option<Snapshot>,
    reversed: bool,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(db_file);
    let storage = on_disk_store(&path).await;

    let a = ArtifactRef::new(artifact, "main").expect("artifact");
    let scope = Scope::Artifact(a.clone());
    let alpha_start = Snapshot::new(ALPHA_START);
    let beta_start = Snapshot::new(BETA_START);

    let alpha = located_node(&a, "alpha", alpha_start);
    let beta = located_node(&a, "beta", beta_start);
    storage
        .apply(changeset(&a, vec![alpha.clone(), beta.clone()]))
        .await
        .expect("apply legacy committed nodes");
    storage
        .apply_embedding_outcomes(&scope, vec![embedded_write(&alpha), embedded_write(&beta)])
        .await
        .expect("apply embeddings");
    assert_eq!(
        embedding_windows(&path, &alpha.core.id).await,
        vec![(ALPHA_START, None)],
        "alpha embedding starts open"
    );
    assert_eq!(
        embedding_windows(&path, &beta.core.id).await,
        vec![(BETA_START, None)],
        "beta embedding starts open"
    );

    let mut alpha_closed = alpha.clone();
    alpha_closed.axes = alpha_closed
        .axes
        .close(
            hylla_test_support::fixtures::fixture_publication_position(),
            true,
        )
        .expect("first retirement");
    alpha_closed.version = SnapshotWindow::open(alpha_start)
        .close(alpha_close)
        .expect("closable alpha window");
    let mut beta_closed = beta.clone();
    let mut later_retirement = hylla_test_support::fixtures::fixture_publication_position();
    later_retirement.snapshot = later_retirement
        .snapshot
        .next()
        .expect("second retirement count");
    beta_closed.axes = beta_closed
        .axes
        .close(later_retirement, true)
        .expect("second retirement");
    beta_closed.version = SnapshotWindow::open(beta_start)
        .close(beta_close)
        .expect("closable beta window");

    let mut nodes = vec![alpha_closed, beta_closed];
    if let Some(extra) = extra {
        nodes.push(located_node(&a, "sibling", extra));
    }
    if reversed {
        nodes.reverse();
    }
    let report = storage
        .apply_cas(changeset(&a, nodes), structural(&alpha))
        .await
        .unwrap_or_else(|error| panic!("multi-close Structural CAS failed: {error:?}"));
    assert_eq!(report.windows_closed, 2, "both committed windows closed");

    assert_eq!(
        open_node_rows(&path, &alpha.core.id).await,
        0,
        "alpha is absent at HEAD"
    );
    assert_eq!(
        open_node_rows(&path, &beta.core.id).await,
        0,
        "beta is absent at HEAD"
    );

    // THE ORACLE, asserted per node: a shared endpoint passes any "both closed"
    // check, so each endpoint is pinned to its OWN node's close.
    assert_eq!(
        embedding_windows(&path, &alpha.core.id).await,
        vec![(ALPHA_START, Some(alpha_close.value()))],
        "alpha embedding must retire at ITS OWN close, not the batch's later close"
    );
    assert_eq!(
        embedding_windows(&path, &beta.core.id).await,
        vec![(BETA_START, Some(beta_close.value()))],
        "beta embedding must retire at ITS OWN close, not the batch's earlier close"
    );

    let head = head_hit_ids(&storage, &path, &scope).await;
    assert!(
        !head.contains(&alpha.core.id) && !head.contains(&beta.core.id),
        "top_k at HEAD returned a closed node: {head:?}"
    );
}

#[tokio::test]
async fn multi_close_batch_retires_each_embedding_at_its_own_node_close() {
    multi_close_retires_each_at_its_own_endpoint(
        "apply-cas-multi-close.sqlite3",
        "github.com/hylla-io/ev1-multi-close",
        Snapshot::committed(1).expect("c1"),
        Snapshot::committed(2).expect("c2"),
        None,
        false,
    )
    .await;
}

#[tokio::test]
async fn multi_close_batch_retires_each_embedding_at_its_own_node_close_reversed() {
    multi_close_retires_each_at_its_own_endpoint(
        "apply-cas-multi-close-reversed.sqlite3",
        "github.com/hylla-io/ev1-multi-close-rev",
        Snapshot::committed(1).expect("c1"),
        Snapshot::committed(2).expect("c2"),
        None,
        true,
    )
    .await;
}

/// The same multi-close shape carrying a WORKING-band sibling. A Structural
/// batch admits a working mint only up to the session base, so the two closes
/// sit at legacy band 0 and `committed(1)` — still distinct endpoints, now with
/// the input form that hid the second refutation.
#[tokio::test]
async fn multi_close_batch_with_working_sibling_retires_each_at_its_own_node_close() {
    multi_close_retires_each_at_its_own_endpoint(
        "apply-cas-multi-close-working.sqlite3",
        "github.com/hylla-io/ev1-multi-close-w",
        Snapshot::new(LEGACY_CLOSE),
        Snapshot::committed(1).expect("c1"),
        Some(Snapshot::working(1, 1).expect("working(1,1)")),
        false,
    )
    .await;
}

#[tokio::test]
async fn multi_close_batch_with_working_sibling_retires_each_at_its_own_node_close_reversed() {
    multi_close_retires_each_at_its_own_endpoint(
        "apply-cas-multi-close-working-rev.sqlite3",
        "github.com/hylla-io/ev1-multi-close-w-rev",
        Snapshot::new(LEGACY_CLOSE),
        Snapshot::committed(1).expect("c1"),
        Some(Snapshot::working(1, 1).expect("working(1,1)")),
        true,
    )
    .await;
}
