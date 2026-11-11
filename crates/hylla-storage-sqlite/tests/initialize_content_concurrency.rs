//! `InitializeContent { expected: Missing }` under real cross-connection
//! contention, and as the one guarded write that creates a node WITH its
//! outgoing edges.
//!
//! Two SEPARATELY opened handles on one on-disk file stand in for two
//! processes: each owns its own SQLite connection, so only SQLite's own
//! locking arbitrates between them, never the per-handle write gate. Raw
//! verification reads use a THIRD connection and `count(node_id)` /
//! `count(from_id)`, never `count(*)` (DL-192).

use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use hylla_model::{
    ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
    Snapshot, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{CasExpectation, CasIntent};
use hylla_storage_sqlite::{SqliteError, SqliteStorage, WriteContention};
use tokio::sync::Barrier;

const RACERS: usize = 16;

fn concept_id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(segment)
        .build()
}

fn concept(segment: &str, content: &str) -> Node {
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
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
        enrichment: None,
    }
}

fn link(from: &NodeId, to: &NodeId, verb: &str) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(verb.into()),
        scope: Scope::Corpus,
        algo_provenance: "test@1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
    }
}

fn create_missing(id: &NodeId) -> CasExpectation {
    CasExpectation {
        node_id: id.clone(),
        expected_version_start: Snapshot::committed(1).expect("c1"),
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Missing,
        },
    }
}

/// Opens the nodes a create links to: a link to a node with no open row is
/// refused before anything lands.
async fn seed_targets(storage: &SqliteStorage, segments: &[&str]) {
    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: segments.iter().map(|s| concept(s, "target")).collect(),
            edges: Vec::new(),
        })
        .await
        .expect("seed link targets");
}

async fn raw_count(path: &std::path::Path, sql: &str, id: &NodeId) -> i64 {
    let conn = rusqlite::Connection::open(path).expect("verification connection");
    conn.query_row(sql, [id.as_str()], |row| row.get(0))
        .expect("count")
}

/// A rival connection holding the file's write lock until [`release`] runs.
fn hold_write_lock(path: &std::path::Path) -> rusqlite::Connection {
    let holder = rusqlite::Connection::open(path).expect("lock holder connection");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("holder takes the write lock");
    holder
}

fn release(holder: &rusqlite::Connection) {
    holder.execute_batch("ROLLBACK").expect("release");
}

async fn node_rows(path: &std::path::Path, id: &NodeId) -> i64 {
    raw_count(
        path,
        "SELECT count(node_id) FROM nodes WHERE node_id = ?1",
        id,
    )
    .await
}

async fn edge_rows_from(path: &std::path::Path, id: &NodeId) -> i64 {
    raw_count(
        path,
        "SELECT count(from_id) FROM edges WHERE from_id = ?1",
        id,
    )
    .await
}

/// The policy a deployment resolves from `storage.write.*`; these numbers are
/// this test's own declaration, sized so sixteen racers queue well inside the
/// lock-wait bound.
fn declared_contention() -> WriteContention {
    WriteContention::new(
        Duration::from_millis(5_000),
        NonZeroU32::new(8).expect("attempts"),
        Duration::from_millis(5),
        Duration::from_millis(200),
    )
    .expect("valid declared contention policy")
}

async fn racing_handle(path: &std::path::Path) -> SqliteStorage {
    let storage = SqliteStorage::open_local(
        path,
        hylla_model::GraphRole::Corpus,
        Some(declared_contention()),
    )
    .await
    .expect("open_local");
    storage
        .configure_write_contention(declared_contention())
        .await
        .expect("configure contention");
    storage
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn sixteen_racers_on_two_handles_yield_one_winner_and_typed_drift_for_every_loser() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-race.db");
    let a = racing_handle(&path).await;
    a.ensure_schema().await.expect("ensure schema");
    let b = racing_handle(&path).await;

    let id = concept_id("sixteen-way-race");
    let barrier = Arc::new(Barrier::new(RACERS));
    let mut tasks = Vec::with_capacity(RACERS);
    for racer in 0..RACERS {
        let storage = if racer % 2 == 0 { a.clone() } else { b.clone() };
        let barrier = Arc::clone(&barrier);
        let id = id.clone();
        tasks.push(tokio::spawn(async move {
            let node = concept("sixteen-way-race", &format!("content from racer {racer}"));
            let cs = ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            };
            barrier.wait().await;
            storage.apply_cas(cs, create_missing(&id)).await
        }));
    }

    let mut winners = 0_usize;
    let mut unexpected = Vec::new();
    for task in tasks {
        match task.await.expect("racer task") {
            Ok(_) => winners += 1,
            Err(SqliteError::CasDrift { .. }) => {}
            Err(other) => unexpected.push(format!("{other:?}")),
        }
    }

    assert!(
        unexpected.is_empty(),
        "every loser must see typed CasDrift, got: {unexpected:#?}"
    );
    assert_eq!(winners, 1, "exactly one racer creates the node");
    assert_eq!(node_rows(&path, &id).await, 1, "one physical row");
}

#[tokio::test]
async fn contention_outliving_the_declared_budget_is_a_typed_exhaustion_never_raw_busy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-exhausted.db");
    let storage = SqliteStorage::open_local(
        &path,
        hylla_model::GraphRole::Corpus,
        Some(
            WriteContention::new(
                Duration::from_millis(20),
                NonZeroU32::new(3).expect("attempts"),
                Duration::from_millis(1),
                Duration::from_millis(4),
            )
            .expect("valid policy"),
        ),
    )
    .await
    .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::from_millis(20),
                NonZeroU32::new(3).expect("attempts"),
                Duration::from_millis(1),
                Duration::from_millis(4),
            )
            .expect("valid policy"),
        )
        .await
        .expect("configure contention");

    let holder = hold_write_lock(&path);

    let id = concept_id("never-created");
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("never-created", "grounded content")],
        edges: Vec::new(),
    };
    let err = storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect_err("the lock is never released inside the budget");
    assert!(
        matches!(err, SqliteError::WriteContention { attempts: 3, .. }),
        "typed exhaustion naming the declared attempt count, got {err:?}"
    );

    release(&holder);
    assert_eq!(node_rows(&path, &id).await, 0, "nothing landed");
}

/// One attempt only, so the write can succeed ONLY by the connection waiting
/// out the rival inside the declared busy timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_declared_busy_timeout_waits_out_a_briefly_held_rival_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-waits.db");
    let storage = SqliteStorage::open_local(
        &path,
        hylla_model::GraphRole::Corpus,
        Some(
            WriteContention::new(
                Duration::from_millis(5_000),
                NonZeroU32::new(1).expect("attempts"),
                Duration::ZERO,
                Duration::ZERO,
            )
            .expect("valid policy"),
        ),
    )
    .await
    .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::from_millis(5_000),
                NonZeroU32::new(1).expect("attempts"),
                Duration::ZERO,
                Duration::ZERO,
            )
            .expect("valid policy"),
        )
        .await
        .expect("configure contention");

    let holder = hold_write_lock(&path);
    let released = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        release(&holder);
    });

    let id = concept_id("created-after-wait");
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("created-after-wait", "grounded content")],
        edges: Vec::new(),
    };
    storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect("the busy timeout outlasts the rival's hold");
    released.await.expect("release task");
    assert_eq!(node_rows(&path, &id).await, 1);
}

/// Zero in-statement wait, so the write can succeed ONLY because the declared
/// backoff slept between attempts: attempt 1 at t=0 and attempt 2 at t=200ms
/// both meet the 250ms hold; attempt 3 lands after the doubled 400ms sleep.
/// The elapsed floor proves both sleeps ran and that the second one doubled.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_declared_backoff_sleeps_and_doubles_between_attempts_until_the_rival_releases() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-backoff.db");
    let storage = SqliteStorage::open_local(
        &path,
        hylla_model::GraphRole::Corpus,
        Some(
            WriteContention::new(
                Duration::ZERO,
                NonZeroU32::new(3).expect("attempts"),
                Duration::from_millis(200),
                Duration::from_millis(400),
            )
            .expect("valid policy"),
        ),
    )
    .await
    .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    let base = Duration::from_millis(200);
    let ceiling = Duration::from_millis(400);
    storage
        .configure_write_contention(
            WriteContention::new(
                Duration::ZERO,
                NonZeroU32::new(3).expect("attempts"),
                base,
                ceiling,
            )
            .expect("valid policy"),
        )
        .await
        .expect("configure contention");

    let holder = hold_write_lock(&path);
    let released = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(250)).await;
        release(&holder);
    });

    let id = concept_id("created-after-backoff");
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("created-after-backoff", "grounded content")],
        edges: Vec::new(),
    };
    let started = std::time::Instant::now();
    storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect("the backoff outlasts the rival's hold");
    let elapsed = started.elapsed();
    released.await.expect("release task");
    assert!(
        elapsed >= base + ceiling,
        "both backoff sleeps ran, the second doubled: elapsed {elapsed:?}"
    );
    assert_eq!(node_rows(&path, &id).await, 1);
}

/// No policy declared: the store runs no retry or wait of its own choosing,
/// and a rival's lock surfaces as the typed refusal naming the ABSENT
/// declaration, distinct from an exhausted declared budget.
#[tokio::test]
async fn contention_on_an_undeclared_store_names_the_missing_declaration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-undeclared.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    assert_eq!(storage.write_contention(), None, "nothing declared");

    let holder = hold_write_lock(&path);

    let id = concept_id("undeclared-write");
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("undeclared-write", "grounded content")],
        edges: Vec::new(),
    };
    let err = storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect_err("the rival holds the lock");
    release(&holder);
    assert!(
        matches!(err, SqliteError::WriteContentionUndeclared { .. }),
        "typed undeclared-policy refusal, got {err:?}"
    );
    assert!(
        err.to_string().contains("configure_write_contention"),
        "the message names the missing declaration: {err}"
    );
    assert_eq!(node_rows(&path, &id).await, 0, "nothing landed");
}

#[tokio::test]
async fn a_declared_policy_is_readable_back_from_the_store() {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
    let policy = declared_contention();
    storage
        .configure_write_contention(policy)
        .await
        .expect("configure contention");
    assert_eq!(storage.write_contention(), Some(policy));
}

#[test]
fn a_policy_builds_from_declared_milliseconds_and_refuses_zero_attempts() {
    let policy = WriteContention::from_millis(5_000, 8, 10, 500).expect("valid millis");
    assert_eq!(policy.busy_timeout(), Duration::from_millis(5_000));
    assert_eq!(policy.max_attempts().get(), 8);
    assert_eq!(policy.base_backoff(), Duration::from_millis(10));
    assert_eq!(policy.max_backoff(), Duration::from_millis(500));
    assert!(matches!(
        WriteContention::from_millis(5_000, 0, 10, 500),
        Err(SqliteError::InvalidWriteContention { .. })
    ));
}

#[test]
fn a_backoff_base_above_its_ceiling_is_refused() {
    let err = WriteContention::new(
        Duration::from_millis(100),
        NonZeroU32::new(2).expect("attempts"),
        Duration::from_millis(50),
        Duration::from_millis(10),
    )
    .expect_err("base above ceiling is not a policy");
    assert!(
        matches!(err, SqliteError::InvalidWriteContention { .. }),
        "typed refusal, got {err:?}"
    );
}

#[tokio::test]
async fn initialize_content_creates_the_node_with_its_outgoing_edges_in_one_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-with-edges.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");

    let id = concept_id("created-with-links");
    let first = concept_id("link-target-one");
    let second = concept_id("link-target-two");
    seed_targets(&storage, &["link-target-one", "link-target-two"]).await;
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("created-with-links", "grounded content")],
        edges: vec![link(&id, &first, "cites"), link(&id, &second, "cites")],
    };

    storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect("create node with its edges");

    assert_eq!(node_rows(&path, &id).await, 1, "node landed");
    assert_eq!(edge_rows_from(&path, &id).await, 2, "both edges landed");
}

#[tokio::test]
async fn initialize_content_with_edges_that_fails_mid_write_lands_neither() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-forced-failure.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");

    let poison = concept_id("poison-target");
    rusqlite::Connection::open(&path)
        .expect("trigger connection")
        .execute_batch(&format!(
            "CREATE TRIGGER forced_edge_failure BEFORE INSERT ON edges
             WHEN NEW.to_id = '{}'
             BEGIN SELECT RAISE(ABORT, 'forced edge failure'); END;",
            poison.as_str().replace('\'', "''")
        ))
        .expect("install forced-failure trigger");

    let id = concept_id("doomed-with-links");
    let healthy = concept_id("healthy-target");
    seed_targets(&storage, &["healthy-target", "poison-target"]).await;
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("doomed-with-links", "grounded content")],
        edges: vec![link(&id, &healthy, "cites"), link(&id, &poison, "cites")],
    };

    let err = storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect_err("the forced edge failure aborts the write");
    assert!(
        matches!(err, SqliteError::Backend(_)),
        "forced failure surfaces as the backend error, got {err:?}"
    );

    assert_eq!(node_rows(&path, &id).await, 0, "node rolled back");
    assert_eq!(edge_rows_from(&path, &id).await, 0, "no edge landed");
}

async fn edge_provenances_from(path: &std::path::Path, id: &NodeId) -> Vec<(String, Option<i64>)> {
    let conn = rusqlite::Connection::open(path).expect("verification connection");
    let mut stmt = conn
        .prepare(
            "SELECT algo_provenance, version_end FROM edges WHERE from_id = ?1 ORDER BY version_start",
        )
        .expect("edge query");
    stmt.query_map([id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("edge rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("row read")
}

/// A rival edge already sourced at a node that does not exist yet is someone
/// else's state: creating the node with an edge of the SAME identity must
/// drift, never upsert over the rival row in place.
#[tokio::test]
async fn initialize_content_refuses_to_overwrite_a_rival_edge_from_the_new_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-rival-edge.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");

    let id = concept_id("not-yet-created");
    let target = concept_id("rival-target");
    let mut rival = link(&id, &target, "cites");
    rival.algo_provenance = "rival@1".into();
    let report = storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![rival],
        })
        .await
        .expect("plain apply lands the rival edge from a missing node");
    assert_eq!(report.edges_written, 1, "rival edge landed");
    assert_eq!(node_rows(&path, &id).await, 0, "the source node is missing");

    let mut mine = link(&id, &target, "cites");
    mine.algo_provenance = "mine@1".into();
    let err = storage
        .apply_cas(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept("not-yet-created", "grounded content")],
                edges: vec![mine],
            },
            create_missing(&id),
        )
        .await
        .expect_err("a same-identity rival edge must not be overwritten");
    assert!(
        matches!(err, SqliteError::CasDrift { .. }),
        "typed drift, got {err:?}"
    );
    assert_eq!(node_rows(&path, &id).await, 0, "node not created");
    assert_eq!(
        edge_provenances_from(&path, &id).await,
        vec![("rival@1".to_string(), None)],
        "rival row unchanged"
    );
}

/// Closed history of a same-identity edge is also someone's state: a
/// `Missing` create proves no edge row of any window is sourced at the id.
#[tokio::test]
async fn initialize_content_refuses_when_closed_edge_history_from_the_new_id_exists() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-closed-rival-edge.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");

    let id = concept_id("history-only");
    let target = concept_id("history-target");
    let mut rival = link(&id, &target, "cites");
    rival.algo_provenance = "rival@1".into();
    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![rival.clone()],
        })
        .await
        .expect("open rival edge");
    rival.axes = rival
        .axes
        .close(
            hylla_test_support::fixtures::fixture_publication_position(),
            true,
        )
        .expect("retired ingest axes");
    rival.version = SnapshotWindow {
        version_start: Snapshot::committed(1).expect("c1"),
        version_end: Some(Snapshot::committed(2).expect("c2")),
    };
    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![rival],
        })
        .await
        .expect("close rival edge");

    let mut mine = link(&id, &target, "cites");
    mine.algo_provenance = "mine@1".into();
    mine.version = SnapshotWindow::open(Snapshot::committed(3).expect("c3"));
    let mut node = concept("history-only", "grounded content");
    node.version = SnapshotWindow::open(Snapshot::committed(3).expect("c3"));
    let mut expect = create_missing(&id);
    expect.expected_version_start = Snapshot::committed(3).expect("c3");
    let err = storage
        .apply_cas(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: vec![mine],
            },
            expect,
        )
        .await
        .expect_err("closed same-identity history is not absence");
    assert!(
        matches!(err, SqliteError::CasDrift { .. }),
        "typed drift, got {err:?}"
    );
    assert_eq!(
        edge_provenances_from(&path, &id).await,
        vec![(
            "rival@1".to_string(),
            Some(Snapshot::committed(2).expect("c2").value())
        )],
        "rival history unchanged"
    );
}

#[tokio::test]
async fn initialize_content_refuses_an_edge_whose_source_is_not_the_new_node() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("initialize-foreign-edge.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");

    let id = concept_id("owner");
    let other = concept_id("someone-else");
    let cs = ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: Scope::Corpus,
        evict_file_paths: Vec::new(),
        nodes: vec![concept("owner", "grounded content")],
        edges: vec![link(&other, &id, "cites")],
    };

    let err = storage
        .apply_cas(cs, create_missing(&id))
        .await
        .expect_err("a foreign-source edge is not part of creating this node");
    assert!(
        matches!(err, SqliteError::CasDrift { .. }),
        "typed drift, got {err:?}"
    );
    assert_eq!(node_rows(&path, &id).await, 0);
    assert_eq!(edge_rows_from(&path, &other).await, 0);
}

/// A forward write, plain or guarded, lands only strictly above everything its
/// scope recorded — a close with no successor included — and a stale one is
/// refused by the write transaction itself, naming the row, with nothing
/// written.
#[tokio::test]
async fn a_forward_write_at_or_below_the_recorded_mark_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("forward-landing.db");
    let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("open_local");
    storage.ensure_schema().await.expect("ensure schema");
    let at = |band: i64| Snapshot::committed(band).expect("band");
    let placed = |segment: &str, band: i64| Node {
        version: SnapshotWindow::open(at(band)),
        ..concept(segment, "grounded content")
    };

    // The mark is a CLOSE at band 3, which no open row shows.
    storage
        .apply(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                axes: hylla_test_support::fixtures::fixture_axes()
                    .close(
                        hylla_test_support::fixtures::fixture_publication_position(),
                        true,
                    )
                    .expect("retired ingest axes"),
                version: SnapshotWindow::open(at(1)).close(at(3)).expect("close"),
                ..concept("earlier", "closed history")
            }],
            edges: Vec::new(),
        })
        .await
        .expect("seed a closed row");

    let stale = |err: &SqliteError, id: &NodeId| {
        matches!(
            err,
            SqliteError::CasDrift {
                id: named,
                cause: hylla_storage::CasDriftCause::StaleSnapshot,
                ..
            } if named == id
        )
    };
    for band in [2, 3] {
        let plain = storage
            .apply_forward(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![placed("late", band)],
                edges: Vec::new(),
            })
            .await
            .expect_err("a plain write at or below the mark");
        assert!(stale(&plain, &concept_id("late")), "band {band}: {plain:?}");

        let mut guarded_expect = create_missing(&concept_id("guarded"));
        guarded_expect.expected_version_start = at(band);
        let guarded = storage
            .apply_cas_forward(
                ChangeSet {
                    position: hylla_test_support::fixtures::fixture_position(),
                    scope: Scope::Corpus,
                    evict_file_paths: Vec::new(),
                    nodes: vec![placed("guarded", band)],
                    edges: Vec::new(),
                },
                guarded_expect,
            )
            .await
            .expect_err("a guarded write at or below the mark");
        assert!(
            stale(&guarded, &concept_id("guarded")),
            "band {band}: {guarded:?}"
        );
    }
    assert_eq!(node_rows(&path, &concept_id("late")).await, 0);
    assert_eq!(node_rows(&path, &concept_id("guarded")).await, 0);

    storage
        .apply_forward(ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![placed("late", 4)],
            edges: Vec::new(),
        })
        .await
        .expect("a plain write above the mark lands");
    let mut guarded_expect = create_missing(&concept_id("guarded"));
    guarded_expect.expected_version_start = at(5);
    storage
        .apply_cas_forward(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![placed("guarded", 5)],
                edges: Vec::new(),
            },
            guarded_expect,
        )
        .await
        .expect("a guarded write above the new mark lands");
    assert_eq!(node_rows(&path, &concept_id("late")).await, 1);
    assert_eq!(node_rows(&path, &concept_id("guarded")).await, 1);
}

/// A write pinned to an artifact's mutation epoch lands only while no other
/// write has touched the artifact since the pin was read — including a
/// same-snapshot rewrite, which moves no high-water mark and so passes the
/// landing rule alone. A corpus batch keeps no epoch, so a pin there refuses.
#[tokio::test]
async fn a_write_pinned_to_an_epoch_refuses_once_another_handle_writes_the_artifact() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("epoch-pin.db");
    let pinned = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("pinned handle");
    pinned.ensure_schema().await.expect("ensure schema");
    let rival = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
        .await
        .expect("rival handle");
    let artifact =
        hylla_model::ArtifactRef::new("github.com/hylla-io/epoch-pin", "shadow/p").expect("ref");
    let scope = Scope::Artifact(artifact.clone());
    let at = |band: i64| Snapshot::committed(band).expect("band");
    let row = |segment: &str, content: &str, window: SnapshotWindow| Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&artifact).segment(segment).build(),
            scope: scope.clone(),
            content: Some(content.to_string()),
            ..concept(segment, content).core
        },
        axes: hylla_test_support::fixtures::fixture_axes(),
        version: window,
        enrichment: None,
    };
    let batch = |nodes: Vec<Node>| ChangeSet {
        position: hylla_test_support::fixtures::fixture_position(),
        scope: scope.clone(),
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    };
    let open = row("n", "as read", SnapshotWindow::open(at(1)));
    pinned.apply(batch(vec![open.clone()])).await.expect("seed");
    let close = |read: &Node| {
        batch(vec![Node {
            axes: read
                .axes
                .close(
                    hylla_test_support::fixtures::fixture_publication_position(),
                    true,
                )
                .expect("retired ingest axes"),
            version: read.version.close(at(2)).expect("close"),
            ..read.clone()
        }])
    };

    let epoch = pinned
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("epoch");
    // Same snapshot, new content: the mark stays at c1.
    rival
        .apply(batch(vec![row(
            "n",
            "rewritten",
            SnapshotWindow::open(at(1)),
        )]))
        .await
        .expect("rival rewrite");
    let err = pinned
        .apply_forward_at_epoch(close(&open), epoch)
        .await
        .expect_err("the artifact changed since the pin");
    assert!(
        matches!(
            &err,
            SqliteError::MutationEpochDrift { scope: s, expected, actual: Some(actual) }
                if *s == scope && *expected == epoch && *actual == epoch + 1
        ),
        "{err:?}"
    );
    let held = pinned.get_node(&scope, &open.core.id).await.expect("open");
    assert_eq!(held.version.version_end, None, "nothing closed");
    assert_eq!(held.core.content.as_deref(), Some("rewritten"));

    let epoch = pinned
        .artifact_mutation_epoch(&artifact)
        .await
        .expect("epoch");
    pinned
        .apply_forward_at_epoch(close(&held), epoch)
        .await
        .expect("an unchanged artifact takes the pinned write");
    assert!(pinned.get_node(&scope, &open.core.id).await.is_err());

    let corpus = pinned
        .apply_forward_at_epoch(
            ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept("pinned-corpus", "c")],
                edges: Vec::new(),
            },
            0,
        )
        .await
        .expect_err("a corpus batch keeps no epoch");
    assert!(
        matches!(
            corpus,
            SqliteError::MutationEpochDrift {
                scope: Scope::Corpus,
                actual: None,
                ..
            }
        ),
        "{corpus:?}"
    );
    assert_eq!(node_rows(&path, &concept_id("pinned-corpus")).await, 0);
}
