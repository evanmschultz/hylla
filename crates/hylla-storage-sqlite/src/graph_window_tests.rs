//! Real SQLite windows must preserve membership and reject changed read state.

use std::num::NonZeroU32;

use hylla_model::{ArtifactRef, NodeId, NodeIdBuilder, Scope};
use hylla_storage::{
    DisplayQuery, GraphWindow, GraphWindowCounts, GraphWindowError, GraphWindowPosition,
    GraphWindowQuery, GraphWindowSize, ReadContext, Storage,
};

use crate::{SqliteError, SqliteStorage, WriteContention};

fn artifact() -> ArtifactRef {
    ArtifactRef::new("fixture/window", "main").expect("artifact")
}

fn id(name: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(name).build()
}

fn query() -> GraphWindowQuery {
    GraphWindowQuery {
        selection: DisplayQuery {
            scope: Scope::Artifact(artifact()),
            include_kinds: vec![],
            exclude_kinds: vec!["hidden".into()],
        },
        window_size: GraphWindowSize::Nodes(NonZeroU32::new(2).expect("node size")),
        position: GraphWindowPosition::First,
        edge_page_size: NonZeroU32::new(1).expect("edge size"),
        edge_after: None,
        edge_class: hylla_storage::GraphWindowEdgeClass::Drawn,
    }
}

async fn seed(store: &SqliteStorage) {
    store.ensure_schema().await.expect("schema");
    store.conn.with_conn(|conn| {
        for (name, kind) in [("a", "function"), ("b", "function"), ("c", "function"), ("d", "hidden")] {
            conn.execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 VALUES ('artifact', 'fixture/window', 'main', ?1, ?2, ?3, 1)",
                (id(name).as_str(), kind, name),
            )?;
        }
        for (from, to, relation) in [
            ("a", "b", "first"), ("a", "b", "second"),
            ("b", "c", "crossing"), ("a", "d", "filtered"),
            ("a", "missing", "unresolved"),
        ] {
            conn.execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id,
                 edge_family, relation_kind, algo_provenance, confidence, confidence_tier, version_start)
                 VALUES ('artifact', 'fixture/window', 'main', ?1, ?2, 'depends_on', ?3, 'fixture', 1.0, 'EXTRACTED', 1)",
                (id(from).as_str(), id(to).as_str(), relation),
            )?;
        }
        Ok(())
    }).await.expect("seed rows");
}

async fn memory() -> SqliteStorage {
    let store = SqliteStorage::open_in_memory().await.expect("open");
    seed(&store).await;
    store
}

async fn read(store: &SqliteStorage, q: GraphWindowQuery) -> GraphWindow {
    Storage::graph_window(store, q, ReadContext::default())
        .await
        .expect("graph window")
}

fn ids(window: &GraphWindow) -> Vec<NodeId> {
    window.nodes.iter().map(|node| node.id.clone()).collect()
}

async fn locked_file(attempts: u32) -> (tempfile::TempDir, SqliteStorage, rusqlite::Connection) {
    let scratch = tempfile::tempdir().expect("owned scratch");
    let path = scratch.path().join("window.db");
    let store = SqliteStorage::open_local(&path).await.expect("open");
    seed(&store).await;
    store
        .conn
        .declare_contention(WriteContention::from_millis(0, attempts, 1, 1).expect("policy"))
        .await
        .expect("declare contention");
    assert_eq!(ids(&read(&store, query()).await), vec![id("a"), id("b")]);
    let rival = rusqlite::Connection::open(&path).expect("rival");
    rival
        .execute_batch("BEGIN EXCLUSIVE")
        .expect("exclusive lock");
    (scratch, store, rival)
}

#[tokio::test]
async fn graph_window_concepts_keep_global_live_members_and_pin_changes() {
    let store = memory().await;
    let concept = "__corpus__@concepts/money";
    store.conn.with_conn(move |conn| {
        conn.execute("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
            VALUES ('corpus','','',?1,'concept.Concept','money',1,'Amounts in cents.')", [concept])?;
        for source in ["a", "c", "missing"] {
            conn.execute("INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,
                relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                VALUES ('artifact','fixture/window','main',?1,?2,'depends_on','expresses','fixture',1,'EXTRACTED',1)",
                (id(source).as_str(), concept))?;
        }
        Ok(())
    }).await.expect("concept rows");
    let first = read(&store, query()).await;
    assert_eq!(first.concept_groups.len(), 1);
    let group = &first.concept_groups[0];
    assert_eq!(group.concept_id.as_str(), concept);
    assert_eq!(group.slug, "money");
    assert_eq!(group.summary, "Amounts in cents.");
    assert_eq!(group.members, vec![id("a"), id("c")]);
    assert!(
        !ids(&first).contains(&id("c")),
        "global membership is not the node window"
    );
    store
        .conn
        .with_conn(move |conn| {
            conn.execute(
                "UPDATE nodes SET content='Updated grounded sense.' WHERE node_id=?1",
                [concept],
            )?;
            Ok(())
        })
        .await
        .expect("change summary");
    let mut stale = query();
    stale.position = GraphWindowPosition::Window(first.window);
    assert!(matches!(
        Storage::graph_window(&store, stale, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
    assert_eq!(
        read(&store, query()).await.concept_groups[0].summary,
        "Updated grounded sense."
    );
    store
        .conn
        .with_conn(move |conn| {
            conn.execute("UPDATE nodes SET content=' ' WHERE node_id=?1", [concept])?;
            Ok(())
        })
        .await
        .expect("invalid summary");
    assert!(matches!(
        Storage::graph_window(&store, query(), ReadContext::default()).await,
        Err(GraphWindowError::Storage(_))
    ));
}

#[tokio::test]
async fn graph_window_lock_exhaustion_is_typed_and_connection_reusable() {
    let (scratch, store, rival) = locked_file(3).await;
    let result = Storage::graph_window(&store, query(), ReadContext::default()).await;
    rival.execute_batch("ROLLBACK").expect("release lock");
    let Err(GraphWindowError::Storage(hylla_storage::StorageError::Backend(error))) = result else {
        panic!("expected typed contention, got {result:?}");
    };
    assert!(matches!(error.downcast_ref::<SqliteError>(),
        Some(SqliteError::WriteContention { attempts: 3, database, .. })
        if database == &scratch.path().join("window.db").display().to_string()));
    let retries = store.lock_retry_snapshot();
    assert_eq!(retries.lock_retries, 2);
    assert_eq!(retries.exhausted, 1);
    assert_eq!(ids(&read(&store, query()).await), vec![id("a"), id("b")]);
    assert_eq!(store.lock_retry_snapshot(), retries);
}

#[tokio::test(flavor = "current_thread")]
async fn graph_window_lock_release_after_retry_succeeds() {
    use std::{
        future::{Future, poll_fn},
        task::Poll,
    };

    let (_scratch, store, rival) = locked_file(3).await;
    let mut reading = Box::pin(Storage::graph_window(
        &store,
        query(),
        ReadContext::default(),
    ));
    let mut released = false;
    let result = poll_fn(|cx| {
        if !released && store.lock_retry_snapshot().lock_retries > 0 {
            rival
                .execute_batch("ROLLBACK")
                .expect("release after observed retry");
            released = true;
        }
        match reading.as_mut().poll(cx) {
            Poll::Ready(result) => Poll::Ready(result),
            Poll::Pending => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    })
    .await;
    if !released {
        rival.execute_batch("ROLLBACK").expect("release on failure");
    }
    assert!(
        released,
        "read must reach the actual lock retry boundary: {result:?}"
    );
    assert_eq!(
        ids(&result.expect("retry succeeds")),
        vec![id("a"), id("b")]
    );
    assert_eq!(store.lock_retry_snapshot().exhausted, 0);
    assert_eq!(ids(&read(&store, query()).await), vec![id("a"), id("b")]);
}

#[tokio::test(flavor = "current_thread")]
async fn graph_window_cancel_during_lock_retry_is_typed_and_connection_reusable() {
    use std::{
        future::{Future, poll_fn},
        task::Poll,
    };

    let (_scratch, store, rival) = locked_file(3).await;
    let context = ReadContext::default();
    let mut reading = Box::pin(Storage::graph_window(&store, query(), context.clone()));
    let mut cancelled = false;
    let result = poll_fn(|cx| {
        if !cancelled && store.lock_retry_snapshot().lock_retries > 0 {
            context.cancel();
            cancelled = true;
        }
        match reading.as_mut().poll(cx) {
            Poll::Ready(result) => Poll::Ready(result),
            Poll::Pending => {
                cx.waker().wake_by_ref();
                Poll::Pending
            }
        }
    })
    .await;
    drop(reading);
    rival.execute_batch("ROLLBACK").expect("release lock");
    assert!(
        cancelled,
        "read must reach lock retry before cancellation: {result:?}"
    );
    let Err(GraphWindowError::Storage(hylla_storage::StorageError::Backend(error))) = result else {
        panic!("expected typed cancellation, got {result:?}");
    };
    assert!(matches!(
        error.downcast_ref::<SqliteError>(),
        Some(SqliteError::ReadCancelled)
    ));
    assert_eq!(store.lock_retry_snapshot().exhausted, 0);
    assert_eq!(ids(&read(&store, query()).await), vec![id("a"), id("b")]);
}

#[tokio::test]
async fn graph_window_first_next_id_counts_and_crossing() {
    let store = memory().await;
    let first = read(&store, query()).await;
    assert_eq!(ids(&first), vec![id("a"), id("b")]);
    assert_eq!(
        first.counts,
        GraphWindowCounts {
            raw_nodes: 4,
            included_nodes: 3,
            excluded_by_kind: [("hidden".into(), 1)].into(),
            drawn_edges: 2,
            filtered_edges: 1,
            unresolved_edges: 1,
            crossing_edges: 1,
        }
    );
    assert_eq!(first.edges.len(), 1);
    assert!(first.edge_next.is_some());
    let mut q = query();
    q.position = GraphWindowPosition::Next(first.next.expect("next node window"));
    let next = read(&store, q).await;
    assert_eq!(ids(&next), vec![id("c")]);
    assert!(next.next.is_none());
    assert!(next.edges.is_empty());
    assert_eq!(next.counts.crossing_edges, 1);
    let mut q = query();
    q.position = GraphWindowPosition::AtId(id("b"));
    assert_eq!(ids(&read(&store, q).await), vec![id("b"), id("c")]);
    for name in ["d", "missing"] {
        let mut q = query();
        q.position = GraphWindowPosition::AtId(id(name));
        let error = Storage::graph_window(&store, q, ReadContext::default())
            .await
            .expect_err("invalid position");
        match (name, error) {
            ("d", GraphWindowError::PositionExcluded(found)) => assert_eq!(found, id(name)),
            ("missing", GraphWindowError::PositionNotFound(found)) => assert_eq!(found, id(name)),
            (_, error) => panic!("wrong position error: {error}"),
        }
    }
}

#[tokio::test]
async fn graph_window_crossing_page_keeps_exact_opposite_identity() {
    let store = memory().await;
    let first = read(&store, query()).await;
    let mut q = query();
    q.position = GraphWindowPosition::Window(first.window.clone());
    q.edge_class = hylla_storage::GraphWindowEdgeClass::Crossing;
    let crossing = read(&store, q.clone()).await;
    assert_eq!(crossing.nodes, first.nodes);
    assert_eq!(crossing.counts, first.counts);
    assert_eq!(crossing.edges.len(), 1);
    assert_eq!(crossing.edges[0].from, id("b"));
    assert_eq!(crossing.edges[0].to, id("c"));
    assert!(crossing.edge_next.is_none());
    q.edge_after = first.edge_next;
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::InvalidCursor)
    ));
    let mut jump = query();
    jump.position = GraphWindowPosition::AtId(crossing.edges[0].to.clone());
    assert_eq!(ids(&read(&store, jump).await), vec![id("c")]);
}

#[tokio::test]
async fn graph_window_edges_drain_without_changing_node_window() {
    let store = memory().await;
    let first = read(&store, query()).await;
    let mut q = query();
    q.position = GraphWindowPosition::Window(first.window.clone());
    q.edge_after = first.edge_next.clone();
    assert!(q.edge_after.is_some());
    let second = read(&store, q).await;
    assert_eq!(second.nodes, first.nodes);
    assert_eq!(second.counts, first.counts);
    assert_eq!(second.edges.len(), 1);
    assert_ne!(first.edges[0], second.edges[0]);
    assert!(second.edge_next.is_none());
    for edge in first.edges.iter().chain(&second.edges) {
        assert_eq!(edge.from, id("a"));
        assert_eq!(edge.to, id("b"));
    }
    let mut q = query();
    q.window_size = GraphWindowSize::WholeCorpus;
    let whole = read(&store, q).await;
    assert_eq!(ids(&whole), vec![id("a"), id("b"), id("c")]);
    assert_eq!(whole.counts.drawn_edges, 3);
    assert_eq!(whole.counts.crossing_edges, 0);
    assert!(whole.next.is_none());
    assert!(whole.edge_next.is_some());
}

#[tokio::test]
async fn graph_window_foreign_cursor_rejected() {
    let store = memory().await;
    let other = memory().await;
    let first = read(&store, query()).await;
    let mut q = query();
    q.position = GraphWindowPosition::Next(first.next.clone().expect("next"));
    assert!(matches!(
        Storage::graph_window(&other, q.clone(), ReadContext::default()).await,
        Err(GraphWindowError::ForeignCursor)
    ));
    q.selection.exclude_kinds.clear();
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::ForeignCursor)
    ));
}

#[tokio::test]
async fn graph_window_same_connection_same_count_mutation_rejected() {
    let store = memory().await;
    let first = read(&store, query()).await;
    store
        .conn
        .with_conn(|conn| {
            conn.execute(
                "UPDATE nodes SET name = 'changed' WHERE node_id = ?1",
                [id("a").as_str()],
            )?;
            Ok(())
        })
        .await
        .expect("same-count write");
    let mut q = query();
    q.position = GraphWindowPosition::Next(first.next.expect("next"));
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
    let mut q = query();
    q.position = GraphWindowPosition::Window(first.window);
    q.edge_after = first.edge_next;
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
    let fresh = read(&store, query()).await;
    assert_eq!(fresh.nodes[0].name, "changed");
}

#[tokio::test]
async fn graph_window_edge_cursor_is_bound_to_window_role_and_revision() {
    let store = memory().await;
    let first = read(&store, query()).await;
    let mut q = query();
    q.position = GraphWindowPosition::Window(first.window.clone());
    q.edge_after = first.next.clone();
    assert!(matches!(
        Storage::graph_window(&store, q.clone(), ReadContext::default()).await,
        Err(GraphWindowError::InvalidCursor)
    ));
    q.edge_after = first.edge_next.clone();
    store
        .conn
        .with_conn(|conn| {
            conn.execute(
                "UPDATE edges SET algo_provenance='changed' WHERE relation_kind='first'",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("edge-only same-count mutation");
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
    let fresh = read(&store, query()).await;
    assert!(fresh.edge_next.is_some());
    let mut q = query();
    q.position = GraphWindowPosition::Window(fresh.window);
    q.edge_after = first.edge_next;
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
}

#[tokio::test]
async fn graph_window_revision_overflow_rolls_back_mutation() {
    let store = memory().await;
    store
        .conn
        .with_conn(|conn| {
            conn.execute(
                "UPDATE graph_window_revision SET revision=9223372036854775807",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("revision boundary");
    assert!(
        store
            .conn
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE nodes SET name='must not land' WHERE node_id=?1",
                    [id("a").as_str()],
                )?;
                Ok(())
            })
            .await
            .is_err()
    );
    assert_eq!(read(&store, query()).await.nodes[0].name, "a");
}

#[tokio::test]
async fn graph_window_other_connection_same_count_edge_mutation_rejected() {
    let scratch = tempfile::tempdir().expect("owned scratch");
    let path = scratch.path().join("window.db");
    let store = SqliteStorage::open_local(&path).await.expect("open");
    seed(&store).await;
    let other = SqliteStorage::open_local(&path)
        .await
        .expect("second connection");
    let first = read(&store, query()).await;
    other
        .conn
        .with_conn(|conn| {
            conn.execute(
                "UPDATE edges SET relation_kind = 'changed' WHERE relation_kind = 'first'",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("external same-count write");
    let mut q = query();
    q.position = GraphWindowPosition::Next(first.next.expect("next"));
    assert!(matches!(
        Storage::graph_window(&store, q, ReadContext::default()).await,
        Err(GraphWindowError::StaleCursor)
    ));
    assert!(read(&store, query()).await.next.is_some());
}
