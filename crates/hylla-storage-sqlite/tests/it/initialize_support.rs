//! Real lock holders and the create-missing write shared by clock and policy tests.
use hylla_model::{
    Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    corpus_concept_namespace,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{CasExpectation, CasIntent};

pub(super) fn concept_id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(segment)
        .build()
}

pub(super) fn concept(segment: &str, content: &str) -> Node {
    Node {
        core: NodeCore {
            id: concept_id(segment),
            scope: Scope::Corpus,
            kind: "concept.Concept".into(),
            name: segment.into(),
            locator: None,
            content: Some(content.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
        enrichment: None,
        position: None,
    }
}

pub(super) fn create_missing(id: &NodeId) -> CasExpectation {
    CasExpectation {
        node_id: id.clone(),
        expected_snapshot_start: Snapshot::committed(1).expect("c1"),
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Missing,
            requires_open: std::collections::BTreeSet::new(),
        },
    }
}

pub(super) async fn raw_count(path: &std::path::Path, sql: &str, id: &NodeId) -> i64 {
    let conn = rusqlite::Connection::open(path).expect("verification connection");
    conn.query_row(sql, [id.as_str()], |row| row.get(0))
        .expect("count")
}

/// A rival connection holding the file's write lock until [`release`] runs.
pub(super) fn hold_write_lock(path: &std::path::Path) -> rusqlite::Connection {
    let holder = rusqlite::Connection::open(path).expect("lock holder connection");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("holder takes the write lock");
    holder
}

pub(super) fn release(holder: &rusqlite::Connection) {
    holder.execute_batch("ROLLBACK").expect("release");
}

pub(super) async fn node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    raw_count(
        path,
        "SELECT count(node_id) FROM nodes WHERE node_id = ?1",
        id,
    )
    .await
}
