//! Control for `hylla_test_support::rows`: a row the test-row builder writes is
//! read by production as the row the caller described.
//!
//! Every read here goes through this crate's public API, never through SQL of
//! the test's own, so the control fails when the builder and the production
//! readers stop agreeing on where a window is stored.
//!
//! - A node is read with `SqliteStorage::get_node_at`, at a snapshot pin.
//! - An edge is read with `SqliteStorage::edges_page` at a pin and over committed history.
//! - An embedding has no production read at a pin: vector search reads the
//!   open rows only. So an embedding is read two ways. `VectorIndex::top_k`
//!   says whether its window is open. The refusal of
//!   `SqliteStorage::apply_ingest_candidate` on an artifact with no published
//!   head reports the highest committed bound its rows hold, which gives the
//!   value written. Neither tells a closed embedding row's start from its end.
//!   The node and edge tests do, and the three builders take the window's
//!   columns and values from one function.

use std::num::NonZeroU32;
use std::path::Path;

use hylla_model::{
    ArtifactRef, EdgeQuery, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate,
    SnapshotWindow,
};
use hylla_storage::{
    INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, VectorIndex,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage};
use hylla_test_support::fixtures::{make_changeset, make_node};
use hylla_test_support::rows::{
    EdgeRow, EmbeddingRow, NodeRow, ScopeKey, Window, embedding_le_bytes, window_column_list,
};

const DIM: usize = 8;
const SCALE: i64 = Snapshot::SCALE;

/// A committed pin far above every window these tests write.
const FAR: i64 = 900 * SCALE;

/// What a read at one pin returned: the window of the row, or nothing.
type Seen = Option<(i64, Option<i64>)>;

async fn open_store(path: &Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(path).await.expect("open_local");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// A second connection on the store's file, for the builder to write through.
fn raw(path: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).expect("raw connection")
}

fn artifact_named(name: &str) -> ArtifactRef {
    ArtifactRef::new(format!("github.com/hylla-io/{name}"), "main").expect("artifact")
}

fn key(artifact: &ArtifactRef) -> ScopeKey<'_> {
    ScopeKey::artifact(artifact.artifact_id.as_str(), artifact.branch.as_str())
}

fn node_id(artifact: &ArtifactRef, segment: &str) -> NodeId {
    NodeIdBuilder::new(artifact).segment(segment).build()
}

fn unit_vector() -> Vec<f32> {
    let mut vector = vec![0.0_f32; DIM];
    vector[0] = 1.0;
    vector
}

fn digest(seed: char) -> IngestDigest {
    IngestDigest::new(std::iter::repeat_n(seed, 64).collect::<String>()).expect("hex digest")
}

fn bounds(window: &SnapshotWindow) -> (i64, Option<i64>) {
    let end = window.snapshot_end.map(Snapshot::value);
    (window.snapshot_start.value(), end)
}

/// The four pins that place a closed committed window: its start, the last pin
/// before its end, the pin before its start, and its end.
fn four_pins(start: i64, end: i64) -> [(i64, Seen, &'static str); 4] {
    let seen = Some((start, Some(end)));
    [
        (start, seen, "visible at its start"),
        (end - SCALE, seen, "visible at the last pin before its end"),
        (start - SCALE, None, "absent before its start"),
        (end, None, "absent at its end"),
    ]
}

/// Production read: `SqliteStorage::get_node_at`, the point-in-time read of
/// one node identity.
async fn node_at(storage: &SqliteStorage, scope: &Scope, id: &NodeId, pin: i64) -> Seen {
    match storage.get_node_at(scope, id, Snapshot::new(pin)).await {
        Ok(node) => Some(bounds(&node.version)),
        Err(SqliteError::NodeNotFound { .. }) => None,
        Err(other) => panic!("node read at {pin}: {other:?}"),
    }
}

/// Each fixture has one edge and one node row per endpoint identity.
fn bind_endpoints(conn: &rusqlite::Connection, from: &NodeId, to: &NodeId) {
    let bound = conn
        .execute(
            "UPDATE edges SET from_row = (SELECT uuid FROM nodes WHERE node_id = ?1),
                              to_row = (SELECT uuid FROM nodes WHERE node_id = ?2)
             WHERE from_id = ?1 AND to_id = ?2",
            [from.as_str(), to.as_str()],
        )
        .expect("bind the fixture edge to its endpoint rows");
    assert_eq!(bound, 1);
}

async fn edge_window(
    storage: &SqliteStorage,
    scope: &Scope,
    from: &NodeId,
    to: &NodeId,
    snapshot: SnapshotPredicate,
) -> Seen {
    let query = EdgeQuery {
        scope: Some(scope.clone()),
        from: Some(from.clone()),
        to: Some(to.clone()),
        snapshot: Some(snapshot),
        ..EdgeQuery::default()
    };
    let limit = NonZeroU32::new(8).expect("limit");
    let page = storage
        .edges_page(query, limit, None)
        .await
        .expect("edge read");
    assert!(
        page.items.len() <= 1,
        "one edge identity has one row at a pin: {:?}",
        page.items
    );
    page.items.first().map(|edge| bounds(&edge.version))
}

/// Production read: `VectorIndex::top_k`, which returns the nodes of `scope`
/// that hold an open embedding row.
async fn open_vectors(storage: &SqliteStorage, scope: &Scope) -> Vec<NodeId> {
    let k = NonZeroU32::new(8).expect("k");
    let hits = storage
        .top_k(&unit_vector(), k, Some(scope))
        .await
        .expect("vector search");
    hits.into_iter().map(|hit| hit.id).collect()
}

/// Production read: `SqliteStorage::apply_ingest_candidate` refuses an
/// artifact that holds committed rows and has no published head, and names the
/// highest committed window bound among its rows.
async fn committed_high_water(storage: &SqliteStorage, artifact: &ArtifactRef) -> i64 {
    let epoch = storage
        .artifact_mutation_epoch(artifact)
        .await
        .expect("mutation epoch");
    let candidate = Snapshot::new(800 * SCALE);
    let refused = storage
        .apply_ingest_candidate(IngestCandidateApply {
            artifact: artifact.clone(),
            expected_base: None,
            expected_mutation_epoch: epoch,
            candidate,
            publication_mapping: None,
            request_digest: digest('a'),
            write_digest: digest('b'),
            changes: make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![make_node(artifact, "candidate", candidate.value())],
            ),
            embeddings: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        })
        .await;
    match refused.map(|_| ()) {
        Err(SqliteError::IngestUnpublishedStateDrift { actual_max, .. }) => actual_max,
        other => panic!("the candidate must be refused for unpublished rows: {other:?}"),
    }
}

#[tokio::test]
async fn a_closed_node_row_is_read_inside_its_window_only() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("node.sqlite3");
    let storage = open_store(&path).await;
    let artifact = artifact_named("rows-node");
    let scope = Scope::Artifact(artifact.clone());
    let id = node_id(&artifact, "closed");
    let (start, end) = (3 * SCALE, 7 * SCALE);

    let written = NodeRow::new(key(&artifact), id.as_str(), Window::closed(start, end))
        .insert(&raw(&path))
        .expect("insert the node row");
    assert_eq!(written, 1, "one statement writes one row");

    for (pin, expected, why) in four_pins(start, end) {
        let seen = node_at(&storage, &scope, &id, pin).await;
        assert_eq!(seen, expected, "{why}");
    }
}

#[tokio::test]
async fn a_closed_edge_row_retains_its_start_and_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("edge.sqlite3");
    let storage = open_store(&path).await;
    let artifact = artifact_named("rows-edge");
    let scope = Scope::Artifact(artifact.clone());
    let from = node_id(&artifact, "from");
    let to = node_id(&artifact, "to");
    let (start, end) = (4 * SCALE, 9 * SCALE);

    {
        let conn = raw(&path);
        for endpoint in [&from, &to] {
            NodeRow::new(key(&artifact), endpoint.as_str(), Window::open(SCALE))
                .insert(&conn)
                .expect("insert an endpoint node");
        }
        let window = Window::closed(start, end);
        let edge = EdgeRow::new(
            key(&artifact),
            from.as_str(),
            to.as_str(),
            "depends_on",
            "calls",
            window,
        );
        assert_eq!(edge.insert(&conn).expect("insert the edge row"), 1);
        bind_endpoints(&conn, &from, &to);
    }

    for (pin, expected, why) in four_pins(start, end) {
        let at = SnapshotPredicate::At(Snapshot::new(pin));
        let seen = edge_window(&storage, &scope, &from, &to, at).await;
        assert_eq!(seen, expected, "{why}");
    }
    let history = SnapshotPredicate::AtOrBefore(Snapshot::new(FAR));
    assert_eq!(
        edge_window(&storage, &scope, &from, &to, history).await,
        Some((start, Some(end)))
    );
}

#[tokio::test]
async fn a_closed_embedding_row_is_not_an_open_vector_and_holds_its_end() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("embedding.sqlite3");
    let storage = open_store(&path).await;
    let artifact = artifact_named("rows-embedding");
    let scope = Scope::Artifact(artifact.clone());
    let closed = node_id(&artifact, "closed");
    let live = node_id(&artifact, "live");
    // An artifact that holds the embedding row and nothing else, so the row's
    // bounds are the only ones the high-water read can report.
    let alone = artifact_named("rows-embedding-alone");
    let orphan = node_id(&alone, "orphan");
    let (start, end) = (5 * SCALE, 8 * SCALE);
    let vector = embedding_le_bytes(&unit_vector());

    {
        let conn = raw(&path);
        NodeRow::new(
            key(&artifact),
            closed.as_str(),
            Window::closed(3 * SCALE, 7 * SCALE),
        )
        .insert(&conn)
        .expect("insert the closed node");
        NodeRow::new(key(&artifact), live.as_str(), Window::open(SCALE))
            .insert(&conn)
            .expect("insert the live node");
        // The live vector makes the search answer non-empty, so the closed
        // row's absence is not read off an empty result.
        let open = Window::open(SCALE);
        EmbeddingRow::new(
            key(&artifact),
            live.as_str(),
            "content",
            vector.clone(),
            open,
        )
        .insert(&conn)
        .expect("insert the live embedding");
        let window = Window::closed(start, end);
        let row = EmbeddingRow::new(
            key(&artifact),
            closed.as_str(),
            "content",
            vector.clone(),
            window,
        );
        assert_eq!(row.insert(&conn).expect("insert the embedding row"), 1);
        EmbeddingRow::new(key(&alone), orphan.as_str(), "content", vector, window)
            .insert(&conn)
            .expect("insert the embedding row that stands alone");
    }

    assert_eq!(
        open_vectors(&storage, &scope).await,
        vec![live],
        "a closed embedding row is no open vector"
    );
    assert_eq!(
        committed_high_water(&storage, &alone).await,
        end,
        "the highest bound of a closed embedding row is its end"
    );
}

#[tokio::test]
async fn an_open_row_of_each_kind_is_read_from_its_start_on() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("open.sqlite3");
    let storage = open_store(&path).await;
    let artifact = artifact_named("rows-open");
    let scope = Scope::Artifact(artifact.clone());
    let from = node_id(&artifact, "from");
    let to = node_id(&artifact, "to");
    let alone = artifact_named("rows-open-alone");
    let orphan = node_id(&alone, "orphan");
    let (node_start, edge_start, vector_start) = (2 * SCALE, 4 * SCALE, 6 * SCALE);
    let vector = embedding_le_bytes(&unit_vector());

    {
        let conn = raw(&path);
        for endpoint in [&from, &to] {
            NodeRow::new(key(&artifact), endpoint.as_str(), Window::open(node_start))
                .insert(&conn)
                .expect("insert an open node");
        }
        let window = Window::open(edge_start);
        EdgeRow::new(
            key(&artifact),
            from.as_str(),
            to.as_str(),
            "depends_on",
            "calls",
            window,
        )
        .insert(&conn)
        .expect("insert the open edge");
        bind_endpoints(&conn, &from, &to);
        let window = Window::open(vector_start);
        EmbeddingRow::new(
            key(&artifact),
            from.as_str(),
            "content",
            vector.clone(),
            window,
        )
        .insert(&conn)
        .expect("insert the open embedding");
        EmbeddingRow::new(key(&alone), orphan.as_str(), "content", vector, window)
            .insert(&conn)
            .expect("insert the open embedding that stands alone");
    }

    let node_seen = Some((node_start, None));
    for (pin, expected) in [
        (node_start, node_seen),
        (FAR, node_seen),
        (node_start - SCALE, None),
    ] {
        let seen = node_at(&storage, &scope, &from, pin).await;
        assert_eq!(seen, expected, "the open node at pin {pin}");
    }

    let edge_seen = Some((edge_start, None));
    for (pin, expected) in [
        (edge_start, edge_seen),
        (FAR, edge_seen),
        (edge_start - SCALE, None),
    ] {
        let snapshot = Snapshot::new(pin);
        for predicate in [
            SnapshotPredicate::At(snapshot),
            SnapshotPredicate::AtOrBefore(snapshot),
        ] {
            let seen = edge_window(&storage, &scope, &from, &to, predicate).await;
            assert_eq!(seen, expected, "the open edge at pin {pin}");
        }
    }

    // Vector search has no pin: an open row is in its answer at every later
    // read. The high-water read gives the start that was written.
    assert_eq!(
        open_vectors(&storage, &scope).await,
        vec![from],
        "an open embedding row is an open vector"
    );
    assert_eq!(
        committed_high_water(&storage, &alone).await,
        vector_start,
        "the only bound of an open embedding row is its start"
    );
}

#[tokio::test]
async fn the_bulk_seed_column_text_names_the_columns_the_builder_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("bulk.sqlite3");
    let storage = open_store(&path).await;
    let artifact = artifact_named("rows-bulk");
    let scope = Scope::Artifact(artifact.clone());
    let by_hand = node_id(&artifact, "by-hand");
    let by_builder = node_id(&artifact, "by-builder");
    let (start, end) = (3 * SCALE, 7 * SCALE);

    {
        let conn = raw(&path);
        let columns = window_column_list();
        let sql = format!(
            "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, {columns}) \
             VALUES ('artifact', ?1, ?2, ?3, 'code.Function', 'n', ?4, ?5)"
        );
        let (artifact_id, branch) = (artifact.artifact_id.as_str(), artifact.branch.as_str());
        conn.execute(&sql, (artifact_id, branch, by_hand.as_str(), start, end))
            .expect("insert a row with the bulk-seed column text");
        NodeRow::new(
            key(&artifact),
            by_builder.as_str(),
            Window::closed(start, end),
        )
        .insert(&conn)
        .expect("insert the same window through the builder");
    }

    for (pin, expected, why) in four_pins(start, end) {
        let hand = node_at(&storage, &scope, &by_hand, pin).await;
        let builder = node_at(&storage, &scope, &by_builder, pin).await;
        assert_eq!(hand, expected, "by hand: {why}");
        assert_eq!(builder, expected, "through the builder: {why}");
    }
}
