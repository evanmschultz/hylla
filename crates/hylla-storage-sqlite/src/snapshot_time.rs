//! When each snapshot was made, and through it when each version row's window
//! opened and closed (DL-595 item 1).
//!
//! The `snapshots` table holds one row per snapshot any window names, written
//! by the triggers [`crate::schema::snapshot_trigger_sql`] puts on every
//! windowed table, so no write path can open or close a window without dating
//! its snapshot. Rows themselves carry no time: millions of node, edge and
//! embedding rows share a handful of snapshots.

use hylla_model::{NodeId, Scope, Snapshot};
use hylla_storage::{RowWindowTimes, SnapshotTime, VersionedRowKind};
use rusqlite::{Connection, OptionalExtension};

use crate::{SqliteError, SqliteStorage, reads::scope_from_columns, scope_columns};

impl SqliteStorage {
    /// Date of an ingest count, never an edit snapshot.
    ///
    /// ```compile_fail
    /// use hylla_model::{Scope, Snapshot};
    /// use hylla_storage_sqlite::SqliteStorage;
    /// async fn wrong_clock(store: &SqliteStorage, scope: &Scope) {
    ///     store.ingest_time(scope, Snapshot::new(1)).await.unwrap();
    /// }
    /// ```
    ///
    /// # Errors
    /// Invalid stored times and backend failures are returned unchanged.
    pub async fn ingest_time(
        &self,
        scope: &Scope,
        ingest_count: hylla_model::IngestCount,
    ) -> Result<Option<hylla_storage::IngestTime>, SqliteError> {
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| ingest_time_in(conn, &scope, ingest_count))
            .await
    }

    /// A graph row's ingest window with its unchanged UUID. Embeddings have
    /// only an edit window and are not returned by this API.
    ///
    /// # Errors
    /// A missing endpoint date is corruption; backend and time errors propagate.
    pub async fn ingest_row_window_times(
        &self,
        uuid: &str,
    ) -> Result<Option<hylla_storage::IngestRowWindowTimes>, SqliteError> {
        let uuid = uuid.to_owned();
        self.conn
            .with_read(move |conn| {
                for (kind, table) in [
                    (VersionedRowKind::Node, "nodes"),
                    (VersionedRowKind::Edge, "edges"),
                ] {
                    let found = conn
                        .query_row(
                            &format!(
                                "SELECT scope_kind, artifact_id, branch, snapshot_start,
                     NULLIF(snapshot_end, 9223372036854775807) FROM {table} WHERE uuid=?1"
                            ),
                            [uuid.as_str()],
                            |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, String>(1)?,
                                    row.get::<_, String>(2)?,
                                    row.get::<_, i64>(3)?,
                                    row.get::<_, Option<i64>>(4)?,
                                ))
                            },
                        )
                        .optional()?;
                    if let Some((scope_kind, artifact_id, branch, start, end)) = found {
                        let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
                        let date = |value| {
                            let count =
                                hylla_model::IngestCount::try_from(value).map_err(|error| {
                                    SqliteError::CorruptRow(format!(
                                        "invalid ingest count: {error}"
                                    ))
                                })?;
                            ingest_time_in(conn, &scope, count)?.ok_or_else(|| {
                                SqliteError::CorruptRow(format!(
                                    "{kind:?} row {uuid} names undated ingest count {value}"
                                ))
                            })
                        };
                        let start = date(start)?;
                        let end = end.map(date).transpose()?;
                        return Ok(Some(hylla_storage::IngestRowWindowTimes {
                            kind,
                            scope,
                            uuid: uuid.clone(),
                            start,
                            end,
                        }));
                    }
                }
                Ok(None)
            })
            .await
    }

    /// When `snapshot` of `scope` was made; `None` when no row of `scope` has
    /// ever named it.
    ///
    /// ```compile_fail
    /// use hylla_model::{IngestCount, Scope};
    /// use hylla_storage_sqlite::SqliteStorage;
    /// async fn wrong_clock(store: &SqliteStorage, scope: &Scope) {
    ///     store.snapshot_time(scope, IngestCount::try_from(1).unwrap()).await.unwrap();
    /// }
    /// ```
    ///
    /// # Errors
    /// [`SqliteError::Time`] for a stored time not in the one stored form;
    /// [`SqliteError::Backend`] on a driver failure.
    pub async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<SnapshotTime>, SqliteError> {
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| snapshot_time_in(conn, &scope, snapshot.value()))
            .await
    }

    /// Every version row of node `id` in `scope`, oldest window first, each
    /// with its uuid and its window dated through its snapshots. Empty when
    /// the node was never written.
    ///
    /// # Errors
    /// As [`Self::row_window_times`].
    pub async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<RowWindowTimes>, SqliteError> {
        let (scope, id) = (scope.clone(), id.clone());
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                let mut stmt = conn.prepare(
                    "SELECT uuid, edit_start, edit_end FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                     ORDER BY edit_start",
                )?;
                let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
                let mut windows = Vec::new();
                while let Some(row) = rows.next()? {
                    windows.push(dated_window(
                        conn,
                        VersionedRowKind::Node,
                        scope.clone(),
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                    )?);
                }
                Ok(windows)
            })
            .await
    }

    /// Every generation of one edge identity, oldest window first, with the
    /// UUID that distinguishes otherwise identical restatements.
    pub async fn edge_windows(
        &self,
        scope: &Scope,
        from: &NodeId,
        to: &NodeId,
        edge_family: &str,
        relation_kind: Option<&str>,
    ) -> Result<Vec<RowWindowTimes>, SqliteError> {
        let (scope, from, to) = (scope.clone(), from.clone(), to.clone());
        let edge_family = edge_family.to_owned();
        let relation_kind = relation_kind.unwrap_or("").to_owned();
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                let mut stmt = conn.prepare(
                    "SELECT uuid, edit_start, edit_end FROM edges
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
                     ORDER BY edit_start",
                )?;
                let mut rows = stmt.query((
                    scope_kind,
                    artifact_id,
                    branch,
                    from.as_str(),
                    to.as_str(),
                    edge_family.as_str(),
                    relation_kind.as_str(),
                ))?;
                let mut windows = Vec::new();
                while let Some(row) = rows.next()? {
                    windows.push(dated_window(
                        conn,
                        VersionedRowKind::Edge,
                        scope.clone(),
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                    )?);
                }
                Ok(windows)
            })
            .await
    }

    /// The node, edge or embedding version row carrying `uuid`, with its
    /// window dated through its snapshots; `None` when no row carries it.
    ///
    /// # Errors
    /// [`SqliteError::CorruptRow`] when the row's window names a snapshot with
    /// no time, which the schema's triggers never allow;
    /// [`SqliteError::Time`] / [`SqliteError::Backend`] as for
    /// [`Self::snapshot_time`].
    pub async fn row_window_times(
        &self,
        uuid: &str,
    ) -> Result<Option<RowWindowTimes>, SqliteError> {
        let uuid = uuid.to_owned();
        self.conn
            .with_read(move |conn| {
                for (kind, table) in [
                    (VersionedRowKind::Node, "nodes"),
                    (VersionedRowKind::Edge, "edges"),
                    (VersionedRowKind::Embedding, "node_embeddings"),
                ] {
                    // A vector-less store has no embedding table to look in.
                    if !table_present(conn, table)? {
                        continue;
                    }
                    let (start, end) = snapshot_columns(table);
                    let found = conn
                        .query_row(
                            &format!(
                                "SELECT scope_kind, artifact_id, branch, {start}, NULLIF({end}, 9223372036854775807)
                                 FROM {table} WHERE uuid = ?1"
                            ),
                            [uuid.as_str()],
                            |row| {
                                Ok((
                                    row.get::<_, String>(0)?,
                                    row.get::<_, String>(1)?,
                                    row.get::<_, String>(2)?,
                                    row.get::<_, i64>(3)?,
                                    row.get::<_, Option<i64>>(4)?,
                                ))
                            },
                        )
                        .optional()?;
                    let Some((scope_kind, artifact_id, branch, start, end)) = found else {
                        continue;
                    };
                    let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
                    return dated_window(conn, kind, scope, uuid.clone(), start, end).map(Some);
                }
                Ok(None)
            })
            .await
    }
}

fn snapshot_columns(table: &str) -> (&'static str, &'static str) {
    if table == "node_embeddings" {
        ("version_start", "version_end")
    } else {
        ("edit_start", "edit_end")
    }
}

/// Whether `table` exists, read through the caller's connection or
/// transaction.
fn table_present(conn: &Connection, table: &str) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get(0),
    )?)
}

/// Deletes the `snapshots` row of every GDD working-band snapshot of one scope
/// that no window names any more, returning how many went.
///
/// A promote re-stamps a session's rows onto the committed snapshot and an
/// abandon deletes them, so afterwards no row dates itself through the working
/// snapshots, and a time kept for one would answer for a snapshot nothing in
/// the graph holds. A working snapshot some window still names (another
/// session's band) keeps its row. Runs inside the caller's transaction, after
/// its last window write.
///
/// # Errors
/// [`SqliteError::Backend`] on a driver failure.
pub(crate) fn forget_unnamed_working_snapshots(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<usize, SqliteError> {
    let working = |column: &str| format!("{column} >= ?4 AND {column} % ?4 != 0");
    let mut named = Vec::new();
    for table in ["nodes", "edges", "node_embeddings"] {
        if !table_present(tx, table)? {
            continue;
        }
        let (start, end) = snapshot_columns(table);
        for column in [start, end] {
            named.push(format!(
                "SELECT {column} FROM {table}
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND {}",
                working(column)
            ));
        }
    }
    Ok(tx.execute(
        &format!(
            "DELETE FROM snapshots
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND {}
               AND snapshot NOT IN ({})",
            working("snapshot"),
            named.join(" UNION ")
        ),
        (scope_kind, artifact_id, branch, Snapshot::SCALE),
    )?)
}

/// One version row's window, dated through the snapshot at each end.
fn dated_window(
    conn: &Connection,
    kind: VersionedRowKind,
    scope: Scope,
    uuid: String,
    start: i64,
    end: Option<i64>,
) -> Result<RowWindowTimes, SqliteError> {
    let dated = |snapshot: i64| {
        snapshot_time_in(conn, &scope, snapshot)?.ok_or_else(|| {
            SqliteError::CorruptRow(format!(
                "{kind:?} row {uuid} names snapshot {snapshot} of {scope:?}, which has no time"
            ))
        })
    };
    let start = dated(start)?;
    let end = end.map(dated).transpose()?;
    Ok(RowWindowTimes {
        kind,
        scope,
        uuid,
        start,
        end,
    })
}

fn ingest_time_in(
    conn: &Connection,
    scope: &Scope,
    ingest_count: hylla_model::IngestCount,
) -> Result<Option<hylla_storage::IngestTime>, SqliteError> {
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    let row = conn
        .query_row(
            "SELECT created_at, backfilled FROM ingest_dates
         WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND ingest_count=?4",
            (scope_kind, artifact_id, branch, ingest_count.value()),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()?;
    row.map(|(created_at, backfilled)| {
        hylla_sqlite::utc::parse(&created_at)?;
        Ok(hylla_storage::IngestTime {
            ingest_count,
            created_at,
            backfilled,
        })
    })
    .transpose()
}

fn snapshot_time_in(
    conn: &Connection,
    scope: &Scope,
    snapshot: i64,
) -> Result<Option<SnapshotTime>, SqliteError> {
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    let row = conn
        .query_row(
            "SELECT created_at, backfilled FROM snapshots
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot = ?4",
            (scope_kind, artifact_id, branch, snapshot),
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?)),
        )
        .optional()?;
    row.map(|(created_at, backfilled)| {
        hylla_sqlite::utc::parse(&created_at)?;
        Ok(SnapshotTime {
            snapshot: Snapshot::new(snapshot),
            created_at,
            backfilled,
        })
    })
    .transpose()
}

/// Every `(table, snapshot)` a window of a windowed table names with no
/// `snapshots` row, plus how many window endpoints were read, so a caller
/// can refuse a vacuous empty answer. The oracle ranges over the rows on
/// disk, never over the write paths it expects.
#[cfg(test)]
pub(crate) async fn undated_window_ends(storage: &SqliteStorage) -> (Vec<(String, i64)>, i64) {
    storage
        .conn
        .with_conn(|conn| {
            let mut undated = Vec::new();
            let mut read = 0_i64;
            for table in ["nodes", "edges", "node_embeddings"] {
                let present: bool = conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
                    [table],
                    |row| row.get(0),
                )?;
                if !present {
                    continue;
                }
                // Enumerate the persisted axes independently of the read API.
                let axes: &[(&str, &str, &str, &str)] = if table == "node_embeddings" {
                    &[("version_start", "version_end", "snapshots", "snapshot")]
                } else {
                    &[
                        ("edit_start", "edit_end", "snapshots", "snapshot"),
                        ("snapshot_start", "snapshot_end", "ingest_dates", "ingest_count"),
                    ]
                };
                for &(start, end, dates, key) in axes {
                let ends = format!(
                    "SELECT scope_kind, artifact_id, branch, {start} AS s FROM {table}
                     UNION ALL
                     SELECT scope_kind, artifact_id, branch, {end} FROM {table}
                     WHERE {end} IS NOT NULL AND {end} < 9223372036854775807"
                );
                read += conn.query_row(&format!("SELECT count(*) FROM ({ends})"), (), |row| {
                    row.get::<_, i64>(0)
                })?;
                let mut stmt = conn.prepare(&format!(
                    "SELECT DISTINCT e.s FROM ({ends}) AS e WHERE NOT EXISTS (
                         SELECT 1 FROM {dates} AS t
                         WHERE t.scope_kind = e.scope_kind AND t.artifact_id = e.artifact_id
                           AND t.branch = e.branch AND t.{key} = e.s)"
                ))?;
                let mut rows = stmt.query(())?;
                while let Some(row) = rows.next()? {
                    undated.push((format!("{table}.{start}"), row.get(0)?));
                }
                }
            }
            Ok::<_, SqliteError>((undated, read))
        })
        .await
        .expect("read window ends")
}

/// Panics unless every window endpoint on disk is dated, and at least one was
/// read.
#[cfg(test)]
pub(crate) async fn assert_every_window_is_dated(storage: &SqliteStorage) {
    let (undated, read) = undated_window_ends(storage).await;
    assert!(read > 0, "no window endpoint was read");
    assert!(undated.is_empty(), "undated window ends: {undated:?}");
}

#[cfg(test)]
mod tests {
    use hylla_model::{ChangeSet, ConfidenceTier, Edge, EdgeFamily, NodeIdBuilder, SnapshotWindow};
    use hylla_test_support::fixtures::{make_node, test_artifact};

    use super::*;

    fn committed(n: i64) -> i64 {
        Snapshot::committed(n).expect("committed").value()
    }

    /// Nodes `a` and `b` and the edge `a -> b`, all opened at `version`.
    fn pair_at(version: i64) -> ChangeSet {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut position = hylla_test_support::fixtures::fixture_position();
        position.snapshot = hylla_model::IngestCount::try_from(version).expect("test ingest count");
        let mut changes = ChangeSet {
            position,
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![
                make_node(&artifact, "a", version),
                make_node(&artifact, "b", version),
            ],
            edges: vec![Edge {
                from: NodeIdBuilder::new(&artifact).segment("a").build(),
                to: NodeIdBuilder::new(&artifact).segment("b").build(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some("calls".into()),
                scope,
                algo_provenance: "lsp@0.1.0".into(),
                confidence: 0.9,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(Snapshot::new(version)),
                axes: hylla_test_support::fixtures::fixture_axes(),
            }],
        };
        let axes = hylla_model::AxisWindows::open(position).expect("test axes");
        for node in &mut changes.nodes {
            node.axes = axes;
        }
        for edge in &mut changes.edges {
            edge.axes = axes;
        }
        changes
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
    }

    /// `(uuid, version_start, version_end)` of every row of `table`.
    async fn version_rows(storage: &SqliteStorage, table: &str) -> Vec<(String, i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                &format!("SELECT uuid, snapshot_start, NULLIF(snapshot_end, 9223372036854775807) FROM {table} ORDER BY rowid"),
                (),
            )
            .await
            .expect("rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((
                row.get(0).expect("uuid"),
                row.get(1).expect("start"),
                row.get(2).expect("end"),
            ));
        }
        out
    }

    fn is_v4_uuid(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 36
            && b.iter().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => *c == b'-',
                _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
            })
            && b[14] == b'4'
            && b"89ab".contains(&b[19])
    }

    /// Every node and edge version row carries its own uuid, a new window
    /// takes a new one while the closed row keeps its own, and each row's
    /// window reads back dated through the snapshot at each end.
    #[tokio::test]
    async fn every_version_row_has_its_own_uuid_and_a_dated_window() {
        let storage = store().await;
        let scope = Scope::Artifact(test_artifact());
        let (c1, c2) = (committed(1), committed(2));

        storage.apply(pair_at(c1)).await.expect("first write");
        let first_nodes = version_rows(&storage, "nodes").await;
        let made = storage
            .snapshot_time(&scope, Snapshot::new(c1))
            .await
            .expect("read")
            .expect("the snapshot a write named is dated");
        assert!(!made.backfilled);
        hylla_sqlite::utc::parse(&made.created_at).expect("the one stored form");

        storage.apply(pair_at(c2)).await.expect("second write");
        let nodes = version_rows(&storage, "nodes").await;
        let edges = version_rows(&storage, "edges").await;
        assert_eq!((nodes.len(), edges.len()), (4, 2));
        for (uuid, start, end) in &first_nodes {
            assert_eq!(*start, c1);
            assert_eq!(*end, None);
            assert!(
                nodes
                    .iter()
                    .any(|(u, s, e)| u == uuid && *s == c1 && *e == Some(c2)),
                "the closed row keeps its uuid: {uuid}"
            );
        }
        let mut seen = std::collections::HashSet::new();
        for (kind, rows) in [
            (VersionedRowKind::Node, &nodes),
            (VersionedRowKind::Edge, &edges),
        ] {
            for (uuid, start, end) in rows {
                assert!(is_v4_uuid(uuid), "{uuid}");
                assert!(seen.insert(uuid.clone()), "{uuid} repeats");
                let times = storage
                    .row_window_times(uuid)
                    .await
                    .expect("read")
                    .expect("a stored uuid is found");
                assert_eq!(times.kind, kind);
                assert_eq!(times.scope, scope);
                assert_eq!(times.start.snapshot.value(), *start);
                assert_eq!(times.end.as_ref().map(|t| t.snapshot.value()), *end);
                let ingest = storage
                    .ingest_row_window_times(uuid)
                    .await
                    .expect("read ingest")
                    .expect("same UUID on the ingest axis");
                assert_eq!(ingest.uuid, *uuid);
                assert_eq!(ingest.kind, kind);
                assert_eq!(ingest.scope, scope);
                assert_eq!(ingest.start.ingest_count.value(), *start);
                assert_eq!(ingest.end.as_ref().map(|t| t.ingest_count.value()), *end);
                if let Some(closed) = &times.end {
                    assert!(times.start.created_at <= closed.created_at);
                }
            }
        }

        let a = NodeIdBuilder::new(&test_artifact()).segment("a").build();
        let windows = storage.node_windows(&scope, &a).await.expect("windows");
        let spans: Vec<_> = windows
            .iter()
            .map(|w| {
                (
                    w.start.snapshot.value(),
                    w.end.as_ref().map(|t| t.snapshot.value()),
                )
            })
            .collect();
        assert_eq!(spans, [(c1, Some(c2)), (c2, None)]);
        assert_eq!(
            storage.row_window_times("not-a-uuid").await.expect("read"),
            None
        );
        assert_every_window_is_dated(&storage).await;
    }

    /// A snapshot named only as the end of a window, by no row's start, is
    /// dated too.
    #[tokio::test]
    async fn a_snapshot_named_only_as_a_window_end_is_dated() {
        let storage = store().await;
        let scope = Scope::Artifact(test_artifact());
        let (c1, c3) = (committed(1), committed(3));
        // c1 is dated first, so the pre-closed row below names an undated
        // snapshot only at its end.
        storage.apply(pair_at(c1)).await.expect("date c1");
        let mut cs = pair_at(c1);
        cs.edges.clear();
        cs.nodes = vec![make_node(&test_artifact(), "c", c1)];
        cs.nodes[0].axes = hylla_model::AxisWindows::open(cs.position).expect("test axes");
        let mut close_position = cs.position;
        close_position.snapshot = hylla_model::IngestCount::try_from(c3).expect("close ingest");
        cs.nodes[0].axes = cs.nodes[0]
            .axes
            .close(close_position, true)
            .expect("close axes");
        cs.position = close_position;
        cs.nodes[0].version = SnapshotWindow::open(Snapshot::new(c1))
            .close(Snapshot::new(c3))
            .expect("forward close");
        storage.apply(cs).await.expect("a pre-closed window");
        let ended = storage
            .snapshot_time(&scope, Snapshot::new(c3))
            .await
            .expect("read")
            .expect("the end snapshot is dated");
        assert!(!ended.backfilled);
        let c = NodeIdBuilder::new(&test_artifact()).segment("c").build();
        let windows = storage.node_windows(&scope, &c).await.expect("windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].end, Some(ended));
        assert_every_window_is_dated(&storage).await;
    }

    /// A snapshot is dated once, by the first row that names it; later rows
    /// at the same snapshot never move its time.
    #[tokio::test]
    async fn a_snapshot_keeps_the_time_it_was_first_named() {
        let storage = store().await;
        let scope = Scope::Artifact(test_artifact());
        let c1 = committed(1);
        storage.apply(pair_at(c1)).await.expect("first write");
        let first = storage
            .snapshot_time(&scope, Snapshot::new(c1))
            .await
            .expect("read")
            .expect("dated");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let mut later = pair_at(c1);
        later.nodes = vec![make_node(&test_artifact(), "c", c1)];
        later.nodes[0].axes = hylla_model::AxisWindows::open(later.position).expect("test axes");
        later.edges.clear();
        storage
            .apply(later)
            .await
            .expect("another row at the same snapshot");
        assert_eq!(
            storage
                .snapshot_time(&scope, Snapshot::new(c1))
                .await
                .expect("read"),
            Some(first)
        );
    }

    /// The measurement behind the trigger gate's cost: two 40 000-node,
    /// 40 000-edge applies (the second closing every window of the first),
    /// with the dating triggers and without, alternated. Ignored because it
    /// measures; run it in a release build.
    #[tokio::test]
    #[ignore = "measurement, not a guard"]
    async fn measure_the_cost_of_dating_snapshots_on_apply() {
        const ROWS: usize = 40_000;
        let artifact = test_artifact();
        let name = |i: usize| format!("n{i}");
        for dated in [true, false, true, false, true, false] {
            let storage = store().await;
            if !dated {
                for table in ["nodes", "edges"] {
                    storage
                        .conn
                        .execute_batch(&format!(
                            "DROP TRIGGER {table}_snapshot_ai; DROP TRIGGER {table}_snapshot_au;"
                        ))
                        .await
                        .expect("drop");
                }
            }
            let mut spent = std::time::Duration::ZERO;
            for band in 1..=2 {
                let mut cs = pair_at(committed(band));
                let edge = cs.edges.remove(0);
                cs.nodes = (0..ROWS)
                    .map(|i| make_node(&artifact, &name(i), committed(band)))
                    .collect();
                cs.edges = (0..ROWS)
                    .map(|i| Edge {
                        from: NodeIdBuilder::new(&artifact).segment(name(i)).build(),
                        to: NodeIdBuilder::new(&artifact)
                            .segment(name((i + 1) % ROWS))
                            .build(),
                        ..edge.clone()
                    })
                    .collect();
                let started = std::time::Instant::now();
                storage.apply(cs).await.expect("apply");
                spent += started.elapsed();
            }
            println!("dated={dated} rows={} spent={spent:?}", 4 * ROWS);
        }
    }

    /// A row whose window names a snapshot with no time is refused on read,
    /// never answered with a guessed time.
    #[tokio::test]
    async fn row_dates_use_ingest_counts_not_release_or_edit_positions() {
        let storage = store().await;
        let mut changes = pair_at(committed(1));
        changes.position = hylla_test_support::fixtures::fixture_position();
        let axes = hylla_model::AxisWindows::open(changes.position).expect("independent axes");
        for node in &mut changes.nodes {
            node.axes = axes;
        }
        for edge in &mut changes.edges {
            edge.axes = axes;
        }
        let scope = changes.scope.clone();
        let id = changes.nodes[0].core.id.clone();
        storage
            .apply(changes)
            .await
            .expect("write independent clocks");
        let windows = storage.node_windows(&scope, &id).await.expect("dated rows");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].start.snapshot.value(), committed(1));
        assert_eq!(windows[0].end, None);
        let ingest = storage
            .ingest_row_window_times(&windows[0].uuid)
            .await
            .expect("ingest uuid lookup")
            .expect("same graph row");
        assert_eq!(ingest.uuid, windows[0].uuid);
        assert_eq!(ingest.kind, VersionedRowKind::Node);
        assert_eq!(ingest.scope, scope);
        assert_eq!(ingest.start.ingest_count.value(), 37);
        assert_eq!(ingest.end, None);
        assert_eq!(
            storage
                .ingest_time(&scope, hylla_model::IngestCount::try_from(37).unwrap())
                .await
                .expect("ingest date"),
            Some(ingest.start)
        );
        assert!(
            storage
                .snapshot_time(&scope, Snapshot::new(37))
                .await
                .expect("no edit at ingest coordinate")
                .is_none()
        );
        assert!(
            storage
                .ingest_time(
                    &scope,
                    hylla_model::IngestCount::try_from(committed(1)).unwrap()
                )
                .await
                .expect("no ingest at edit coordinate")
                .is_none()
        );
        assert_every_window_is_dated(&storage).await;
    }

    #[tokio::test]
    async fn equal_number_clocks_keep_distinct_dates_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clock-dates.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let coordinate = committed(1);
        storage.apply(pair_at(coordinate)).await.unwrap();
        let scope = Scope::Artifact(test_artifact());
        storage
            .conn
            .execute_batch(
                "UPDATE snapshots SET created_at='2001-02-03T04:05:06.007Z',backfilled=1;
             UPDATE ingest_dates SET created_at='2002-03-04T05:06:07.008Z',backfilled=0;",
            )
            .await
            .unwrap();
        let edit = storage
            .snapshot_time(&scope, Snapshot::new(coordinate))
            .await
            .unwrap()
            .unwrap();
        let ingest = storage
            .ingest_time(
                &scope,
                hylla_model::IngestCount::try_from(coordinate).unwrap(),
            )
            .await
            .unwrap()
            .unwrap();
        assert_ne!(edit.created_at, ingest.created_at);
        assert!(edit.backfilled);
        assert!(!ingest.backfilled);
        let uuid = version_rows(&storage, "nodes").await[0].0.clone();
        assert_eq!(
            storage
                .row_window_times(&uuid)
                .await
                .unwrap()
                .unwrap()
                .start,
            edit
        );
        assert_eq!(
            storage
                .ingest_row_window_times(&uuid)
                .await
                .unwrap()
                .unwrap()
                .start,
            ingest
        );
        drop(storage);
        let reopened = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        reopened.ensure_schema().await.unwrap();
        assert_eq!(
            reopened
                .row_window_times(&uuid)
                .await
                .unwrap()
                .unwrap()
                .start,
            edit
        );
        assert_eq!(
            reopened
                .ingest_row_window_times(&uuid)
                .await
                .unwrap()
                .unwrap()
                .start,
            ingest
        );
        assert_every_window_is_dated(&reopened).await;
    }

    #[tokio::test]
    async fn pruning_an_unnamed_working_edit_preserves_equal_number_ingest_date() {
        let storage = store().await;
        let coordinate = Snapshot::SCALE + 1;
        let scope = Scope::Artifact(test_artifact());
        let artifact = test_artifact();
        storage
            .conn
            .with_conn(move |conn| {
                for (table, key) in [("snapshots", "snapshot"), ("ingest_dates", "ingest_count")] {
                    conn.execute(
                        &format!(
                            "INSERT INTO {table}
                    (scope_kind,artifact_id,branch,{key},created_at,backfilled)
                    VALUES ('artifact',?1,?2,?3,'2001-02-03T04:05:06.007Z',1)"
                        ),
                        (
                            artifact.artifact_id.as_str(),
                            artifact.branch.as_str(),
                            coordinate,
                        ),
                    )?;
                }
                assert_eq!(
                    forget_unnamed_working_snapshots(
                        conn,
                        "artifact",
                        artifact.artifact_id.as_str(),
                        artifact.branch.as_str()
                    )?,
                    1
                );
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            storage
                .snapshot_time(&scope, Snapshot::new(coordinate))
                .await
                .unwrap()
                .is_none()
        );
        let ingest = storage
            .ingest_time(
                &scope,
                hylla_model::IngestCount::try_from(coordinate).unwrap(),
            )
            .await
            .unwrap()
            .expect("edit prune must not remove an ingest date");
        assert_eq!(ingest.created_at, "2001-02-03T04:05:06.007Z");
        assert!(ingest.backfilled);
    }

    async fn install_old_mixed_trigger(storage: &SqliteStorage) {
        storage
            .conn
            .execute_batch(
                "DROP TRIGGER nodes_snapshot_ai;
             CREATE TRIGGER nodes_snapshot_ai AFTER INSERT ON nodes BEGIN
                 INSERT OR IGNORE INTO snapshots(scope_kind,artifact_id,branch,snapshot,created_at)
                 VALUES(NEW.scope_kind,NEW.artifact_id,NEW.branch,NEW.snapshot_start,
                     '2001-02-03T04:05:06.007Z');
             END;",
            )
            .await
            .unwrap();
    }

    async fn temporal_schema_bytes(storage: &SqliteStorage) -> Vec<(String, String)> {
        storage
            .conn
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT name,sql FROM sqlite_master
                WHERE sql IS NOT NULL ORDER BY type,name",
                )?;
                Ok(stmt
                    .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?)
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn populated_mixed_trigger_schema_refuses_before_mutation() {
        let storage = store().await;
        storage.apply(pair_at(committed(1))).await.unwrap();
        install_old_mixed_trigger(&storage).await;
        let before = temporal_schema_bytes(&storage).await;
        let scope = Scope::Artifact(test_artifact());
        let edit = storage
            .snapshot_time(&scope, Snapshot::new(committed(1)))
            .await
            .unwrap();
        let ingest = storage
            .ingest_time(
                &scope,
                hylla_model::IngestCount::try_from(committed(1)).unwrap(),
            )
            .await
            .unwrap();
        assert!(matches!(
            storage.ensure_schema().await,
            Err(SqliteError::IncompatibleTemporalSchema { .. })
        ));
        assert_eq!(temporal_schema_bytes(&storage).await, before);
        assert_eq!(
            storage
                .snapshot_time(&scope, Snapshot::new(committed(1)))
                .await
                .unwrap(),
            edit
        );
        assert_eq!(
            storage
                .ingest_time(
                    &scope,
                    hylla_model::IngestCount::try_from(committed(1)).unwrap()
                )
                .await
                .unwrap(),
            ingest
        );
    }

    #[tokio::test]
    async fn empty_mixed_trigger_schema_is_replaced_and_dates_both_clocks() {
        let storage = store().await;
        install_old_mixed_trigger(&storage).await;
        storage
            .ensure_schema()
            .await
            .expect("no old dates require provenance repair");
        let schema = temporal_schema_bytes(&storage).await;
        let sql = &schema
            .iter()
            .find(|(name, _)| name == "nodes_snapshot_ai")
            .unwrap()
            .1;
        assert!(sql.contains("NEW.edit_start"), "{sql}");
        assert!(!sql.contains("NEW.snapshot_start"), "{sql}");
        let mut changes = pair_at(committed(1));
        changes.position = hylla_test_support::fixtures::fixture_position();
        let axes = hylla_model::AxisWindows::open(changes.position).unwrap();
        for node in &mut changes.nodes {
            node.axes = axes;
        }
        for edge in &mut changes.edges {
            edge.axes = axes;
        }
        storage.apply(changes).await.unwrap();
        let scope = Scope::Artifact(test_artifact());
        assert!(
            storage
                .snapshot_time(&scope, Snapshot::new(committed(1)))
                .await
                .unwrap()
                .is_some()
        );
        assert!(
            storage
                .snapshot_time(&scope, Snapshot::new(37))
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            storage
                .ingest_time(&scope, hylla_model::IngestCount::try_from(37).unwrap())
                .await
                .unwrap()
                .is_some()
        );
        assert_every_window_is_dated(&storage).await;
    }

    #[tokio::test]
    async fn an_ingest_window_with_an_undated_count_fails_loud() {
        let storage = store().await;
        storage.apply(pair_at(committed(1))).await.unwrap();
        let uuid = version_rows(&storage, "nodes").await[0].0.clone();
        assert!(
            storage
                .ingest_row_window_times(&uuid)
                .await
                .unwrap()
                .is_some()
        );
        storage
            .conn
            .execute("DELETE FROM ingest_dates", ())
            .await
            .unwrap();
        assert!(matches!(
            storage.ingest_row_window_times(&uuid).await,
            Err(SqliteError::CorruptRow(_))
        ));
        assert!(storage.row_window_times(&uuid).await.unwrap().is_some());
        let (missing, read) = undated_window_ends(&storage).await;
        assert!(read > 0);
        assert!(!missing.is_empty());
        assert!(
            missing
                .iter()
                .all(|(axis, _)| axis.ends_with(".snapshot_start"))
        );
    }

    #[tokio::test]
    async fn a_window_with_an_undated_snapshot_fails_loud() {
        let storage = store().await;
        storage.apply(pair_at(committed(1))).await.expect("write");
        storage
            .conn
            .execute("DELETE FROM snapshots", ())
            .await
            .expect("undate");
        let (uuid, _, _) = version_rows(&storage, "nodes").await.remove(0);
        let err = storage
            .row_window_times(&uuid)
            .await
            .expect_err("an undated window has no honest answer");
        assert!(matches!(err, SqliteError::CorruptRow(_)), "{err:?}");
    }
}
