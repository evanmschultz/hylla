//! A stored window end equal to the open end reads as open.
//!
//! Corpus files will store a window's open end as [`OPEN`] instead of NULL.
//! Readers must be ready before any row holds it: such a row decodes with no
//! end, is never a closed or working-band row, and moves the high water by its
//! start only. These cases write such rows by raw insert, as no writer does yet.
//! A HEAD read of such a row is left to the later format piece, so these cases
//! read at a committed snapshot.

use futures::StreamExt;
use hylla_model::axes::OPEN;
use hylla_model::{
    ArtifactRef, EdgeQuery, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::VectorIndex;
use hylla_test_support::rows::{
    EdgeRow, EmbeddingRow, NodeRow, ScopeKey, Window, embedding_le_bytes,
};
use rusqlite::Connection;
use rusqlite::types::Value;

use crate::window::null_open::not_open_end;
use crate::window::open_end;
use crate::{SqliteError, SqliteStorage};

/// The width the vector table is configured at.
const DIM: usize = 8;

/// Which kind of row a case writes with the open end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seeded {
    Node,
    Edge,
    Embedding,
}

impl Seeded {
    fn table(self) -> &'static str {
        match self {
            Self::Node => "nodes",
            Self::Edge => "edges",
            Self::Embedding => "node_embeddings",
        }
    }
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/open-end", "main").expect("artifact")
}

fn committed(band: i64) -> Snapshot {
    Snapshot::committed(band).expect("committed")
}

fn id(name: &str) -> String {
    NodeIdBuilder::new(&artifact())
        .segment(name)
        .build()
        .as_str()
        .to_owned()
}

/// A store with two open nodes, `a` and `b`, at committed band 1, and one
/// row of `seeded` that starts at band 2 and ends at the open end: node `c`,
/// an edge from `a` to `b`, or a vector of `a`.
async fn seeded_store(seeded: Seeded) -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(std::num::NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("dim");
    storage.ensure_schema().await.expect("schema");
    let artifact = artifact();
    let open_end = Window {
        start: committed(2).value(),
        end: Some(OPEN),
    };
    storage
        .conn
        .with_conn_once(move |conn| {
            let scope = ScopeKey::artifact(&artifact.artifact_id, &artifact.branch);
            let baseline = Window::open(committed(1).value());
            NodeRow::new(scope, &id("a"), baseline).insert(conn)?;
            NodeRow::new(scope, &id("b"), baseline).insert(conn)?;
            match seeded {
                Seeded::Node => NodeRow::new(scope, &id("c"), open_end).insert(conn)?,
                Seeded::Edge => {
                    let inserted = EdgeRow::new(scope, &id("a"), &id("b"), "depends_on", "imports", open_end)
                        .insert(conn)?;
                    conn.execute("UPDATE edges SET from_row = (SELECT uuid FROM nodes WHERE node_id = ?1), to_row = (SELECT uuid FROM nodes WHERE node_id = ?2) WHERE from_id = ?1 AND to_id = ?2", (id("a"), id("b")))?;
                    inserted
                }
                Seeded::Embedding => EmbeddingRow::new(
                    scope,
                    &id("a"),
                    "content",
                    embedding_le_bytes(&[1.0; DIM]),
                    open_end,
                )
                .insert(conn)?,
            };
            Ok(())
        })
        .await
        .expect("seed");
    storage
}

/// The stored end of the seeded row, read raw.
async fn stored_end(storage: &SqliteStorage, seeded: Seeded) -> Option<i64> {
    let sql = format!(
        "SELECT snapshot_end FROM {} WHERE snapshot_start = ?1",
        seeded.table()
    );
    storage
        .conn
        .with_read(move |conn| Ok(conn.query_row(&sql, [committed(2).value()], |row| row.get(0))?))
        .await
        .expect("raw end")
}

/// Whether the seeded row reads as an open row at band 2: present, with no
/// end, and never refused as corrupt.
async fn reads_as_open(storage: &SqliteStorage, seeded: Seeded) -> bool {
    let scope = Some(Scope::Artifact(artifact()));
    let at = Some(SnapshotPredicate::At(committed(2)));
    match seeded {
        Seeded::Node => {
            let rows: Vec<_> = storage
                .nodes(NodeQuery {
                    scope,
                    snapshot: at,
                    ..NodeQuery::default()
                })
                .collect()
                .await;
            rows.into_iter().any(|row| {
                let row = row.expect("a node with the open end is not corrupt");
                row.core.id.as_str() == id("c") && row.version.is_open()
            })
        }
        Seeded::Edge => {
            let rows: Vec<_> = storage
                .edges(EdgeQuery {
                    scope,
                    snapshot: at,
                    ..EdgeQuery::default()
                })
                .collect()
                .await;
            rows.into_iter().any(|row| {
                let row = row.expect("an open edge between open nodes is not corrupt");
                row.from.as_str() == id("a") && row.version.is_open()
            })
        }
        Seeded::Embedding => {
            let a = NodeIdBuilder::new(&artifact()).segment("a").build();
            let open = VectorIndex::vectors_open_at(
                storage,
                &Scope::Artifact(artifact()),
                std::slice::from_ref(&a),
                committed(3),
            )
            .await
            .expect("vectors open at");
            open == vec![a]
        }
    }
}

/// Each row with the open end reads as open, is no closed or working-band
/// row, and moves the high water by its start only.
#[tokio::test]
async fn a_row_whose_end_is_the_open_end_reads_as_open() {
    let layout = crate::window::Layout::NullOpen;
    let cases = [
        // (name, seeded, high water: nodes and edges count the row's start)
        ("node", Seeded::Node, committed(2)),
        ("edge", Seeded::Edge, committed(2)),
        ("embedding", Seeded::Embedding, committed(1)),
    ];
    for (name, seeded, high_water) in cases {
        let storage = seeded_store(seeded).await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        assert!(
            reads_as_open(&storage, seeded).await,
            "{name}: reads as open"
        );
        assert_eq!(
            storage.high_water(&scope).await.expect("high water"),
            high_water,
            "{name}: the high water counts the start, not the open end"
        );
        assert_eq!(
            storage.working_band_state(&artifact).await.expect("band"),
            None,
            "{name}: the open end is no working close"
        );
        storage
            .conn
            .with_read({
                let artifact = artifact.clone();
                move |conn| {
                    crate::artifact_mutation::reject_unpublished_committed_state(
                        conn,
                        layout,
                        &artifact,
                        Some(committed(2).value()),
                    )
                }
            })
            .await
            .unwrap_or_else(|e| panic!("{name}: the open end is no committed close: {e:?}"));

        let report = storage
            .reconcile_working_band(&artifact, 2)
            .await
            .expect("reconcile");
        assert_eq!(
            (
                report.working_rows_removed,
                report.committed_rows_reopened,
                report.bands_ahead.as_slice(),
                report.reopen_anomalies.as_slice(),
            ),
            (0, 0, [].as_slice(), [].as_slice()),
            "{name}: reconcile finds no stranded close"
        );
        assert_eq!(
            stored_end(&storage, seeded).await,
            Some(OPEN),
            "{name}: reconcile leaves the open end as it is"
        );
    }
}

/// Each read of closed rows finds a row with a real closed end and leaves a
/// row whose end is the open end out: the closed-history overlap reads of
/// `apply`, the board's closed-change reads, and the Compact pin check.
#[tokio::test]
async fn the_closed_row_reads_leave_the_open_end_out() {
    let layout = crate::window::Layout::NullOpen;
    let cases = [
        // (name, the stored end of node `c` and of the edge, rows each read finds)
        ("closed", committed(5).value(), 1),
        ("open end", OPEN, 0),
    ];
    for (name, end, expected) in cases {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let artifact = artifact();
        let found = storage
            .conn
            .with_conn_once(move |conn| {
                let scope = ScopeKey::artifact(&artifact.artifact_id, &artifact.branch);
                let baseline = Window::open(committed(1).value());
                let seeded = Window {
                    start: committed(2).value(),
                    end: Some(end),
                };
                NodeRow::new(scope, &id("a"), baseline).insert(conn)?;
                NodeRow::new(scope, &id("b"), baseline).insert(conn)?;
                NodeRow::new(scope, &id("c"), seeded)
                    .kind("work.card")
                    .insert(conn)?;
                EdgeRow::new(scope, &id("a"), &id("b"), "depends_on", "imports", seeded)
                    .insert(conn)?;

                let text = |value: &str| Value::Text(value.to_owned());
                let scope_values = vec![
                    text(scope.scope_kind),
                    text(scope.artifact_id),
                    text(scope.branch),
                ];
                let with = |rest: Vec<Value>| [scope_values.clone(), rest].concat();
                let inside = Value::Integer(committed(3).value());
                let node = vec![text(&id("c")), inside.clone(), Value::Null];
                let edge = vec![
                    text(&id("a")),
                    text(&id("b")),
                    text("depends_on"),
                    text("imports"),
                    inside,
                    Value::Null,
                ];
                let since = vec![Value::Integer(0), text("[]"), Value::Integer(100)];
                let reads: [(&str, String, Vec<Value>); 7] = [
                    (
                        "node overlap",
                        crate::apply::CLOSED_WINDOW_OVERLAP_SQL
                            .get(layout)
                            .to_owned(),
                        with(node.clone()),
                    ),
                    (
                        "node overlap chunk",
                        crate::apply::closed_node_overlaps_sql(layout, 1),
                        with(node),
                    ),
                    (
                        "edge overlap",
                        crate::apply::CLOSED_EDGE_WINDOW_OVERLAP_SQL
                            .get(layout)
                            .to_owned(),
                        with(edge.clone()),
                    ),
                    (
                        "edge overlap chunk",
                        crate::apply::closed_edge_overlaps_sql(layout, 1),
                        with(edge),
                    ),
                    (
                        "board nodes closed",
                        crate::work_changes::NODES_CLOSED_SQL.get(layout).to_owned(),
                        with(since.clone()),
                    ),
                    (
                        "board edges closed",
                        crate::work_changes::edges_sql(layout, "idx_edges_closed", "snapshot_end"),
                        with(since),
                    ),
                    (
                        "pin outrun",
                        format!(
                            "SELECT 1 WHERE ({})",
                            crate::board_text::OUTRUN_SQL.get(layout)
                        ),
                        with(vec![Value::Integer(0)]),
                    ),
                ];
                let mut found = Vec::new();
                for (read, sql, values) in reads {
                    let mut statement = conn.prepare(&sql)?;
                    let mut rows = statement.query(rusqlite::params_from_iter(values))?;
                    let mut count = 0;
                    while rows.next()?.is_some() {
                        count += 1;
                    }
                    found.push((read, count));
                }
                Ok(found)
            })
            .await
            .expect("reads");
        for (read, count) in found {
            assert_eq!(count, expected, "{name}: {read}");
        }
    }
}

/// The detail column of each line of `sql`'s query plan.
fn plan(conn: &Connection, sql: &str) -> Result<Vec<String>, SqliteError> {
    let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
    let mut rows = statement.raw_query();
    let mut details = Vec::new();
    while let Some(row) = rows.next()? {
        details.push(row.get::<_, String>(3)?);
    }
    Ok(details)
}

/// `sql` with every open-end guard taken out: the statement as it was before
/// the guard.
fn unguarded(sql: &str) -> String {
    [
        concat!(" AND ", not_open_end!()),
        concat!(" AND +", not_open_end!()),
        concat!(" AND ", not_open_end!("later.")),
        concat!(" AND ", not_open_end!("c.")),
        concat!(" AND +", not_open_end!("n.")),
        concat!(" AND +", not_open_end!("e.")),
    ]
    .iter()
    .fold(sql.to_owned(), |text, guard| text.replace(guard, ""))
}

/// The indexes a plan names.
fn indexes(plan: &[String]) -> Vec<String> {
    let mut names: Vec<String> = plan
        .iter()
        .filter_map(|detail| detail.split(" INDEX ").nth(1))
        .map(|rest| {
            rest.split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect();
    names.sort();
    names
}

/// The guard leaves each closed-band statement on the indexes it used, bounds
/// above every range it seeks on the end, and the high water seeks its
/// endpoint index and its start index.
#[tokio::test]
async fn the_open_end_guard_keeps_each_statement_on_its_index() {
    let layout = crate::window::Layout::NullOpen;
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("schema");
    storage
        .conn
        .with_read(move |conn| {
            let board_edges_closed =
                crate::work_changes::edges_sql(layout, "idx_edges_closed", "snapshot_end");
            let guarded = [
                (
                    "node pre-session close",
                    crate::node_rows::PROMOTE_PRE_SESSION_CLOSE_SQL.get(layout),
                ),
                (
                    "node residue",
                    crate::node_rows::DELETE_WORKING_RESIDUE_SQL.get(layout),
                ),
                (
                    "node reopen",
                    crate::node_rows::REOPEN_GUARDED_SQL.get(layout),
                ),
                (
                    "edge pre-session close",
                    crate::edge_rows::PROMOTE_PRE_SESSION_CLOSE_SQL.get(layout),
                ),
                (
                    "edge residue",
                    crate::edge_rows::DELETE_WORKING_RESIDUE_SQL.get(layout),
                ),
                (
                    "edge reopen",
                    crate::edge_rows::REOPEN_EDGE_GUARDED_SQL.get(layout),
                ),
                (
                    "node anomaly",
                    crate::reconcile::REOPEN_ANOMALY_SQL.get(layout),
                ),
                (
                    "edge anomaly",
                    crate::reconcile::REOPEN_EDGE_ANOMALY_SQL.get(layout),
                ),
                (
                    "node overlap",
                    crate::apply::CLOSED_WINDOW_OVERLAP_SQL.get(layout),
                ),
                (
                    "node overlap chunk",
                    crate::apply::FULL_CLOSED_NODE_OVERLAPS_SQL[layout.index()].as_str(),
                ),
                (
                    "edge overlap",
                    crate::apply::CLOSED_EDGE_WINDOW_OVERLAP_SQL.get(layout),
                ),
                (
                    "edge overlap chunk",
                    crate::apply::FULL_CLOSED_EDGE_OVERLAPS_SQL[layout.index()].as_str(),
                ),
                (
                    "board nodes closed",
                    crate::work_changes::NODES_CLOSED_SQL.get(layout),
                ),
                ("board edges closed", board_edges_closed.as_str()),
                ("pin outrun", crate::board_text::OUTRUN_SQL.get(layout)),
            ];
            // The hot board reads seek the closed rows from a lower end; each
            // must stop below the open-end entries, not walk them.
            let bounded_reads = ["board nodes closed", "board edges closed", "pin outrun"];
            for (name, sql) in guarded {
                assert_ne!(unguarded(sql), sql, "{name}: carries the guard");
                assert!(sql.contains(open_end!()), "{name}: the guard is a literal");
                let before = indexes(&plan(conn, &unguarded(sql))?);
                let guarded_plan = plan(conn, sql)?;
                assert_eq!(indexes(&guarded_plan), before, "{name}");
                let seeks_from_below: Vec<&String> = guarded_plan
                    .iter()
                    .filter(|detail| detail.contains("snapshot_end>"))
                    .collect();
                for detail in &seeks_from_below {
                    assert!(
                        detail.contains("snapshot_end<?"),
                        "{name}: the range on the end is bounded above: {detail}"
                    );
                }
                if bounded_reads.contains(&name) {
                    assert!(
                        !seeks_from_below.is_empty(),
                        "{name}: seeks the closed rows by end: {guarded_plan:?}"
                    );
                }
            }
            // The open-end arm seeks the starts above the endpoint arm's
            // result, never the closed rows' index, whose open-end entries it
            // would walk one by one.
            for (sql, (endpoints, starts, closed)) in crate::reads::HIGH_WATER_SQL.iter().zip([
                (
                    "idx_nodes_high_water",
                    "idx_nodes_opened",
                    "idx_nodes_closed",
                ),
                (
                    "idx_edges_high_water",
                    "idx_edges_opened",
                    "idx_edges_closed",
                ),
            ]) {
                assert!(
                    sql.contains(open_end!()),
                    "the high water's guard is a literal"
                );
                let names = indexes(&plan(conn, sql)?);
                assert!(names.iter().any(|n| n == endpoints), "{names:?}");
                assert!(names.iter().any(|n| n == starts), "{names:?}");
                assert!(!names.iter().any(|n| n == closed), "{names:?}");
            }
            Ok(())
        })
        .await
        .expect("plans");
}
