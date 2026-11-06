//! Synthetic cursor guards for board-cursor-plan-stability.
//! VM tripwires measure work, not a limit on supported graph size.

use super::*;
use crate::WriteContention;

const PAGE: i64 = 256;
const DENSE: usize = 4096;
const SPARSE: usize = 3;
const NOISE: usize = 8192;

#[derive(Clone, Copy, Debug)]
enum Stats {
    Absent,
    Fresh,
    Stale,
}

#[derive(Clone, Copy, Debug)]
enum Path {
    IncomingDense,
    IncomingSparse,
    Nodes,
    OpenedNodes,
    OpenedEdges,
    Addressed(i64),
}

impl Path {
    fn read(self, scope: &Scope) -> KeysetRead {
        let at = Snapshot::committed(3).expect("pin");
        match self {
            Self::IncomingDense | Self::IncomingSparse => edge_keyset_read(&EdgeQuery {
                scope: Some(scope.clone()),
                to: Some(
                    serde_json::from_value(serde_json::json!(match self {
                        Self::IncomingDense => "dense",
                        _ => "sparse",
                    }))
                    .expect("synthetic target id"),
                ),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            }),
            Self::OpenedEdges => edge_keyset_read(&EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::After(Snapshot::new(0))),
                ..Default::default()
            }),
            Self::Nodes | Self::OpenedNodes => ordinary_node_keyset_read(
                &NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(match self {
                        Self::Nodes => SnapshotPredicate::At(at),
                        _ => SnapshotPredicate::After(Snapshot::new(0)),
                    }),
                    ..Default::default()
                },
                NODE_COLUMNS,
            ),
            Self::Addressed(band) => SqliteStorage::work_addressed_read(
                scope.clone(),
                Snapshot::committed(band).expect("historical pin"),
                vec!["reader".into()],
            ),
        }
    }

    fn expected(self) -> Vec<ProjectedRow> {
        let mut rows = Vec::new();
        for n in 0..DENSE + SPARSE + NOISE {
            let target = if n < DENSE {
                "dense"
            } else if n < DENSE + SPARSE {
                "sparse"
            } else {
                "noise"
            };
            let selected = match self {
                Self::IncomingDense => target == "dense",
                Self::IncomingSparse => target == "sparse",
                Self::Addressed(band) => match band {
                    1 => n < DENSE,
                    2 => (DENSE..DENSE + SPARSE).contains(&n),
                    3 => n < DENSE + SPARSE,
                    _ => unreachable!("declared historical pin"),
                },
                _ => true,
            };
            if !selected {
                continue;
            }
            if matches!(self, Self::Addressed(_)) {
                rows.push(ProjectedRow::Id(format!("source-{n:05}")));
                continue;
            }
            for band in 1..=3_i64 {
                if !matches!(self, Self::OpenedNodes | Self::OpenedEdges) && band != 3 {
                    continue;
                }
                rows.push(ProjectedRow::Window(
                    format!("source-{n:05}"),
                    band * Snapshot::SCALE,
                    (band < 3).then_some((band + 1) * Snapshot::SCALE),
                ));
            }
        }
        rows
    }

    fn budget(self) -> i32 {
        // Existing guards: delta_statements_seek_past_unrelated_rows uses 70,000;
        // bulk_node_drain_does_not_revisit_the_full_identity_set_per_chunk uses 1,000,000.
        // Accepted measured controls: incoming resumed 21,103, nodes 8,986,
        // opened <=8,465, addressed 120,307. Do not raise these to fit a bad plan.
        match self {
            Self::Addressed(_) => 1_000_000,
            _ => 70_000,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ProjectedRow {
    Window(String, i64, Option<i64>),
    // The addressed constructor exposes membership, not stored windows.
    Id(String),
}

#[derive(Debug)]
struct PageEvidence {
    rows: Vec<ProjectedRow>,
    after: Option<Vec<Value>>,
    steps: i32,
    sorts: i32,
    plan: Vec<(i64, i64, i64, String)>,
}

type Tuning = (String, i64, i64, i64);

fn tuning(conn: &mut rusqlite::Connection) -> Result<Tuning, SqliteError> {
    Ok((
        conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?,
        conn.query_row("PRAGMA cache_size", [], |r| r.get(0))?,
        conn.query_row("PRAGMA mmap_size", [], |r| r.get(0))?,
        conn.query_row("PRAGMA busy_timeout", [], |r| r.get(0))?,
    ))
}

async fn fixture(stats: Stats) -> (tempfile::TempDir, SqliteStorage, Tuning) {
    let dir = tempfile::tempdir().expect("owned synthetic state");
    let store = SqliteStorage::open_local(dir.path().join("cursor.db"))
        .await
        .expect("file adapter");
    store
        .configure_write_contention(WriteContention::from_millis(10, 2, 0, 0).expect("policy"))
        .await
        .expect("writer and reader policy");
    store
        .use_write_ahead_log()
        .await
        .expect("WorkGraph WAL and both-connection tuning");
    store.ensure_schema().await.expect("real schema");
    store.conn.with_conn(move |conn| {
        // Stale means accurate statistics for a small prefix, then unchanged statistics
        // while the target distribution and retained history grow.
        let insert = |conn: &rusqlite::Connection, from: usize, to: usize| -> Result<(), SqliteError> {
            let tx = conn.unchecked_transaction()?;
            for n in from..to {
                let id = format!("source-{n:05}");
                let target = if n < DENSE { "dense" } else if n < DENSE + SPARSE { "sparse" } else { "noise" };
                for band in 1..=3_i64 {
                    // Dense recipients leave in window two; sparse recipients join then.
                    let addressed = match band {
                        1 => n < DENSE,
                        2 => (DENSE..DENSE + SPARSE).contains(&n),
                        3 => n < DENSE + SPARSE,
                        _ => unreachable!(),
                    };
                    let mut recipients = vec![format!("window-{band}")];
                    if addressed { recipients.push("reader".into()); }
                    let content = serde_json::json!({"author": "writer", "to": recipients}).to_string();
                    let start = band * Snapshot::SCALE;
                    let end = (band < 3).then_some((band + 1) * Snapshot::SCALE);
                    tx.execute("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,content,version_start,version_end) VALUES ('artifact','cursor','main',?1,'work.comment',?1,?2,?3,?4)", rusqlite::params![id, content, start, end])?;
                    tx.execute("INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end) VALUES ('artifact','cursor','main',?1,?2,'depends_on','on','fixture',1,'extracted',?3,?4)", rusqlite::params![id, target, start, end])?;
                }
            }
            tx.commit()?;
            Ok(())
        };
        insert(conn, 0, 16)?;
        if matches!(stats, Stats::Stale) { conn.execute_batch("ANALYZE")?; }
        insert(conn, 16, DENSE + SPARSE + NOISE)?;
        if matches!(stats, Stats::Fresh) { conn.execute_batch("ANALYZE")?; }
        let count: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema WHERE name='sqlite_stat1'", [], |row| row.get(0))?;
        assert_eq!(count, i64::from(!matches!(stats, Stats::Absent)));
        Ok(())
    }).await.expect("synthetic statistics state");
    // Each planner must first read its schema after the retained statistics exist.
    // A reader cannot reload them with ANALYZE because it is query-only.
    drop(store);
    let store = SqliteStorage::open_local(dir.path().join("cursor.db"))
        .await
        .expect("reopen completed statistics fixture");
    store
        .configure_write_contention(WriteContention::from_millis(10, 2, 0, 0).expect("policy"))
        .await
        .expect("reopened writer and reader policy");
    store
        .use_write_ahead_log()
        .await
        .expect("reopened WorkGraph WAL and both-connection tuning");
    let declared = store
        .conn
        .with_conn(tuning)
        .await
        .expect("production WAL tuning");
    assert_eq!(declared.0, "wal");
    assert!(
        declared.1 < 0 && declared.2 > 0,
        "production mapping/cache enabled"
    );
    assert_eq!(
        declared.3,
        i64::try_from(
            store
                .write_contention()
                .expect("declared policy")
                .busy_timeout()
                .as_millis()
        )
        .expect("timeout fits")
    );
    (dir, store, declared)
}

fn statistics(conn: &mut rusqlite::Connection, stats: Stats) -> Result<(), SqliteError> {
    let total = i64::try_from((DENSE + SPARSE + NOISE) * 3).expect("fixture fits");
    for table in ["nodes", "edges"] {
        let actual: i64 =
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(actual, total, "real retained cardinality");
    }
    let distribution = conn
        .prepare("SELECT to_id, count(*) FROM edges GROUP BY to_id ORDER BY to_id")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(
        distribution,
        vec![
            ("dense".into(), (DENSE * 3) as i64),
            ("noise".into(), (NOISE * 3) as i64),
            ("sparse".into(), (SPARSE * 3) as i64)
        ]
    );
    let present: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE name='sqlite_stat1'",
        [],
        |r| r.get(0),
    )?;
    if matches!(stats, Stats::Absent) {
        assert_eq!(present, 0, "no planner statistics");
        return Ok(());
    }
    assert_eq!(present, 1);
    let rows = conn.prepare("SELECT idx, stat FROM sqlite_stat1 WHERE idx IN ('idx_nodes_opened','idx_edges_opened','idx_edges_into') ORDER BY idx")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let cardinality = if matches!(stats, Stats::Fresh) {
        total
    } else {
        16 * 3
    };
    let per_band = cardinality / 3;
    let per_target = if matches!(stats, Stats::Fresh) {
        cardinality / 3
    } else {
        cardinality
    };
    assert_eq!(
        rows,
        vec![
            (
                "idx_edges_into".into(),
                format!(
                    "{cardinality} {cardinality} {cardinality} {cardinality} {per_target} {}",
                    per_target / 3
                )
            ),
            (
                "idx_edges_opened".into(),
                format!("{cardinality} {cardinality} {cardinality} {cardinality} {per_band}")
            ),
            (
                "idx_nodes_opened".into(),
                format!("{cardinality} {cardinality} {cardinality} {cardinality} {per_band}")
            ),
        ],
        "exact planner rows for dense/sparse/history fixture stats={stats:?}"
    );
    Ok(())
}

async fn page(
    store: &SqliteStorage,
    path: Path,
    scope: Scope,
    after: Option<Vec<Value>>,
    writer: bool,
) -> PageEvidence {
    let operation = move |conn: &mut rusqlite::Connection| {
        let read = path.read(&scope);
        let (sql, binds) = read.chunk_sql(after.as_deref(), PAGE)?;
        let plan = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
            .query_map(rusqlite::params_from_iter(&binds), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut statement = conn.prepare(&sql)?;
        let mut found = Vec::new();
        let mut last = after.clone();
        {
            let mut rows = statement.query(rusqlite::params_from_iter(&binds))?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(
                    if matches!(
                        path,
                        Path::IncomingDense | Path::IncomingSparse | Path::OpenedEdges
                    ) {
                        "from_id"
                    } else {
                        "node_id"
                    },
                )?;
                found.push(if matches!(path, Path::Addressed(_)) {
                    ProjectedRow::Id(id)
                } else {
                    ProjectedRow::Window(
                        id,
                        row.get::<_, i64>("version_start")?,
                        row.get::<_, Option<i64>>("version_end")?,
                    )
                });
                last = Some(chunk_row_key(row, &read.keys, read.keys.len())?);
            }
        }
        Ok(PageEvidence {
            rows: found,
            after: last,
            steps: statement.get_status(rusqlite::StatementStatus::VmStep),
            sorts: statement.get_status(rusqlite::StatementStatus::Sort),
            plan,
        })
    };
    if writer {
        store.conn.with_conn(operation).await
    } else {
        store.conn.with_read(operation).await
    }
    .expect("production SQL on configured adapter connection")
}

#[tokio::test]
async fn ordinary_board_cursor_plans_are_page_local_across_statistics() {
    assert_page_local_across_statistics(&[
        Path::IncomingDense,
        Path::IncomingSparse,
        Path::Nodes,
        Path::OpenedNodes,
        Path::OpenedEdges,
        Path::Addressed(1),
        Path::Addressed(2),
        Path::Addressed(3),
    ])
    .await;
}

#[test]
fn ordinary_node_pin_disqualifies_only_the_outer_start_term() {
    let at = Snapshot::committed(3).expect("pin");
    for snapshot in [
        None,
        Some(SnapshotPredicate::At(at)),
        Some(SnapshotPredicate::At(Snapshot::new(at.value() + 1))),
        Some(SnapshotPredicate::Before(at)),
        Some(SnapshotPredicate::AtOrBefore(at)),
        Some(SnapshotPredicate::After(at)),
        Some(SnapshotPredicate::AtOrAfter(at)),
        Some(SnapshotPredicate::ClosedAfter(at)),
    ] {
        let q = NodeQuery {
            scope: Some(Scope::Artifact(
                ArtifactRef::new("cursor", "main").expect("scope"),
            )),
            snapshot,
            ..Default::default()
        };
        let original = node_keyset_read(&q, NODE_COLUMNS);
        let ordinary = ordinary_node_keyset_read(&q, NODE_COLUMNS);
        assert_eq!(ordinary.params, original.params, "bindings {snapshot:?}");
        assert_eq!(ordinary.keys, original.keys, "cursor keys {snapshot:?}");
        assert_eq!(ordinary.clauses.len(), original.clauses.len());
        for (actual, expected) in ordinary.clauses.iter().zip(&original.clauses) {
            if snapshot == Some(SnapshotPredicate::At(at)) && expected == "version_start <= ?" {
                assert_eq!(actual, "+version_start <= ?");
            } else {
                assert_eq!(actual, expected, "membership/successor clause {snapshot:?}");
            }
        }
        if snapshot == Some(SnapshotPredicate::At(at)) {
            assert!(
                ordinary
                    .clauses
                    .iter()
                    .any(|clause| clause == "+version_start <= ?")
            );
            assert!(
                ordinary
                    .clauses
                    .iter()
                    .any(|clause| clause.contains("succ.version_start <= ?"))
            );
            assert!(
                ordinary
                    .params
                    .iter()
                    .skip(3)
                    .all(|value| matches!(value, Value::Integer(_)))
            );
        }
    }
}

#[tokio::test]
async fn ordinary_node_cursor_plans_are_page_local_across_statistics() {
    assert_page_local_across_statistics(&[Path::Nodes]).await;
}

async fn assert_page_local_across_statistics(paths: &[Path]) {
    let scope = Scope::Artifact(ArtifactRef::new("cursor", "main").expect("scope"));
    let mut violations = Vec::new();
    for stats in [Stats::Absent, Stats::Fresh, Stats::Stale] {
        let (_dir, store, declared) = fixture(stats).await;
        assert_ne!(Path::Addressed(1).expected(), Path::Addressed(2).expected());
        assert_ne!(Path::Addressed(2).expected(), Path::Addressed(3).expected());
        assert_ne!(Path::Addressed(1).expected(), Path::Addressed(3).expected());
        for writer in [false, true] {
            let observed = if writer {
                store.conn.with_conn(tuning).await
            } else {
                store.conn.with_read(tuning).await
            }
            .expect("connection tuning");
            assert_eq!(
                observed, declared,
                "both connections use production WAL declaration stats={stats:?} writer={writer}"
            );
            let verify = move |conn: &mut rusqlite::Connection| {
                let query_only: i64 = conn.query_row("PRAGMA query_only", [], |row| row.get(0))?;
                assert_eq!(
                    query_only,
                    i64::from(!writer),
                    "distinct writer/query-only reader stats={stats:?} writer={writer}"
                );
                statistics(conn, stats)
            };
            if writer {
                store.conn.with_conn(verify).await
            } else {
                store.conn.with_read(verify).await
            }
            .expect("actual and planner-visible cardinalities");
            eprintln!(
                "cursor settings stats={stats:?} writer={writer} journal/cache/mmap/busy={observed:?}"
            );
            for &path in paths {
                let expected = path.expected();
                let mut actual = Vec::new();
                let mut after = None;
                let mut pages = 0;
                let mut total = 0_i64;
                loop {
                    let evidence = page(&store, path, scope.clone(), after, writer).await;
                    // Reporting and assertions run after the adapter releases its lock.
                    eprintln!(
                        "cursor page stats={stats:?} writer={writer} path={path:?} page={pages} rows={} vm={} sorts={} plan={:?}",
                        evidence.rows.len(),
                        evidence.steps,
                        evidence.sorts,
                        evidence.plan
                    );
                    if evidence.steps >= path.budget() {
                        violations.push(format!("stats={stats:?} writer={writer} path={path:?} page={pages} vm={} budget={}", evidence.steps, path.budget()));
                    }
                    total += i64::from(evidence.steps);
                    let empty = evidence.rows.is_empty();
                    actual.extend(evidence.rows);
                    after = evidence.after;
                    pages += 1;
                    assert!(
                        pages <= expected.len() / usize::try_from(PAGE).expect("positive page") + 2,
                        "cursor must advance"
                    );
                    if empty {
                        break;
                    }
                }
                assert_eq!(
                    actual, expected,
                    "exact ordered projection (addressed IDs only; node/edge IDs and windows) stats={stats:?} writer={writer} path={path:?}"
                );
                assert_eq!(
                    pages,
                    expected
                        .len()
                        .div_ceil(usize::try_from(PAGE).expect("page"))
                        + 1,
                    "includes exhausted query after short last page"
                );
                eprintln!(
                    "cursor drain stats={stats:?} writer={writer} path={path:?} pages={pages} vm={total}"
                );
            }
        }
    }
    assert!(
        violations.is_empty(),
        "ordinary cursor page-local VM budget violations:\n{}",
        violations.join("\n")
    );
}
