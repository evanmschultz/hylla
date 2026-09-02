//! Grades the SCOPE TRIPLE `promote_working` hands the orphan-embedding sweep.
//!
//! ONE fixture, TWO scopes on ONE real on-disk database. S1 runs the GDD close
//! plus `promote_working`; S2 holds an ORPHAN — an open `node_embeddings` row
//! whose identity has no open `nodes` row — that the promotion must not touch.
//!
//! S2 is an ORPHAN rather than a live node-and-embedding pair on purpose. The
//! sweep's anti-join correlates each embedding to the node in that embedding's
//! OWN scope, so a live S2 pair survives an over-broad predicate exactly as it
//! survives a correct one and grades nothing. Only an out-of-scope ORPHAN is a
//! row an over-broad predicate can reach.
//!
//! Raw verification reads go through a SECOND real libsql connection on the same
//! file and use `count(node_id)`, never `count(*)` (DL-192 misplan hazard).

use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    EmbeddingOutcome, EmbeddingWrite, PromoteWorking, VectorIndex, WorkingClose, WorkingSetOp,
};
use hylla_storage_libsql::LibsqlStorage;

const DIM: usize = 8;
const REGION_A: &str = "ef46db3751d8e999";

fn probe_vec() -> Vec<f32> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = 1.0;
    v
}

fn located_node(a: &ArtifactRef, segment: &str, snapshot: i64) -> Node {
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
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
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
        expected_version_start: node.version.version_start,
        expected_content_fingerprint: node.core.content_fingerprint(),
        outcome: EmbeddingOutcome::Embedded(probe_vec()),
    }
}

async fn second_conn(path: &std::path::Path) -> libsql::Connection {
    libsql::Builder::new_local(path)
        .build()
        .await
        .expect("second libsql handle")
        .connect()
        .expect("second connection")
}

/// `(total rows, OPEN rows)` for one identity in one artifact.
async fn embedding_rows(path: &std::path::Path, artifact_id: &str, id: &NodeId) -> (i64, i64) {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT count(node_id), \
             sum(CASE WHEN version_end IS NULL THEN 1 ELSE 0 END) \
             FROM node_embeddings WHERE artifact_id = ?1 AND node_id = ?2",
            libsql::params![artifact_id, id.as_str()],
        )
        .await
        .expect("embedding row query");
    let row = rows.next().await.expect("row read").expect("row present");
    (
        row.get::<i64>(0).expect("total"),
        row.get::<Option<i64>>(1).expect("open").unwrap_or(0),
    )
}

/// The stored `version_end` of an identity's single node row — the endpoint the
/// promotion re-stamps forward, and the value the sweep reads its retirement
/// endpoint from.
async fn node_close(path: &std::path::Path, artifact_id: &str, id: &NodeId) -> Option<i64> {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT version_end FROM nodes WHERE artifact_id = ?1 AND node_id = ?2",
            libsql::params![artifact_id, id.as_str()],
        )
        .await
        .expect("node close query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<Option<i64>>(0).expect("version_end")
}

async fn open_node_rows(path: &std::path::Path, artifact_id: &str, id: &NodeId) -> i64 {
    let conn = second_conn(path).await;
    let mut rows = conn
        .query(
            "SELECT count(node_id) FROM nodes \
             WHERE artifact_id = ?1 AND node_id = ?2 AND version_end IS NULL",
            libsql::params![artifact_id, id.as_str()],
        )
        .await
        .expect("open node count query");
    let row = rows.next().await.expect("row read").expect("row present");
    row.get::<i64>(0).expect("open node count")
}

/// The promotion must retire the identity IT closed and nothing else.
///
/// (a) fails on a wrong, stale or working-band triple — the S1 orphan survives.
/// (b) fails on a scope-free or otherwise over-broad predicate — the S2 orphan,
/// which no promotion touched, is retired.
#[tokio::test]
async fn promote_sweep_retires_only_the_promoted_scope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("promote-sweep-scope.sqlite3");
    let storage = LibsqlStorage::open_local(&path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");

    let committed2 = Snapshot::committed(2).expect("committed(2)");
    let committed3 = Snapshot::committed(3).expect("committed(3)");

    // S1 — the promotion scope.
    let s1 = ArtifactRef::new("github.com/hylla-io/sweep-scope-a", "main").expect("artifact a");
    let s1_scope = Scope::Artifact(s1.clone());
    let s1_node = located_node(&s1, "doomed", committed2.value());
    storage
        .apply(changeset(&s1, vec![s1_node.clone()]))
        .await
        .expect("apply S1 node");
    storage
        .apply_embedding_outcomes(&s1_scope, vec![embedded_write(&s1_node)])
        .await
        .expect("apply S1 embedding");

    // S2 — a DIFFERENT artifact, same branch. Node and embedding are minted by
    // the real production writers; only the node CLOSE is direct SQL, because
    // `apply` would sweep the row this fixture must preserve and its
    // verification read would then raise `CasDrift` on it.
    let s2 = ArtifactRef::new("github.com/hylla-io/sweep-scope-b", "main").expect("artifact b");
    let s2_scope = Scope::Artifact(s2.clone());
    let s2_node = located_node(&s2, "bystander", committed2.value());
    storage
        .apply(changeset(&s2, vec![s2_node.clone()]))
        .await
        .expect("apply S2 node");
    storage
        .apply_embedding_outcomes(&s2_scope, vec![embedded_write(&s2_node)])
        .await
        .expect("apply S2 embedding");
    {
        let conn = second_conn(&path).await;
        let closed = conn
            .execute(
                "UPDATE nodes SET version_end = ?1 \
                 WHERE artifact_id = ?2 AND node_id = ?3 AND version_end IS NULL",
                libsql::params![
                    committed3.value(),
                    s2.artifact_id.as_str(),
                    s2_node.core.id.as_str()
                ],
            )
            .await
            .expect("seed the S2 orphan by direct SQL");
        assert_eq!(closed, 1, "S2 seed must close exactly one node row");
    }

    // The fixture only grades anything if S2 really is an orphan before the
    // promotion: open embedding, no open node.
    assert_eq!(
        open_node_rows(&path, s2.artifact_id.as_str(), &s2_node.core.id).await,
        0,
        "S2 seed must leave NO open node row"
    );
    assert_eq!(
        embedding_rows(&path, s2.artifact_id.as_str(), &s2_node.core.id).await,
        (1, 1),
        "S2 seed must leave exactly one OPEN embedding row"
    );

    // S1's GDD session deletes the node, then commits.
    storage
        .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
            scope: s1_scope.clone(),
            id: s1_node.core.id.clone(),
            expected_snapshot: committed2,
            expected_region_hash: HashHex::parse(REGION_A).expect("region hash"),
        })])
        .await
        .expect("S1 working close");
    let promote = storage
        .promote_working(PromoteWorking {
            artifact: s1.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        })
        .await;

    // Read committed state BEFORE unwrapping: a promotion that errored still
    // owes both halves an observation, and unwrapping first would abort the
    // test before either assertion is reached.
    let s1_embeddings = embedding_rows(&path, s1.artifact_id.as_str(), &s1_node.core.id).await;
    let s2_embeddings = embedding_rows(&path, s2.artifact_id.as_str(), &s2_node.core.id).await;
    // S1's node close is diagnostic, not an assertion: paired with a deliberate
    // mid-promotion error it distinguishes a promotion that rolled back whole
    // (close still the working value) from one that committed its node legs
    // while the retirement escaped the transaction (close at committed(3)).
    let s1_close = node_close(&path, s1.artifact_id.as_str(), &s1_node.core.id).await;
    eprintln!(
        "promote={:?} s1_node_close={s1_close:?} \
         s1_embeddings={s1_embeddings:?} s2_embeddings={s2_embeddings:?}",
        promote.as_ref().map(|r| r.committed_snapshot)
    );

    assert_eq!(
        s1_embeddings.1, 0,
        "the promoted scope's deleted identity must have ZERO open embedding rows"
    );
    assert_eq!(
        s2_embeddings,
        (1, 1),
        "the out-of-scope orphan must be untouched: still exactly one OPEN embedding row"
    );
    promote.expect("promote_working");
}
