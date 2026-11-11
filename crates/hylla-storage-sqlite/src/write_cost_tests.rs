//! What one board card write costs as the board grows, by the work of the
//! statements that read history.
//!
//! A card write lands a new version of its column's node, so that node holds
//! one version per card ever written into the column. Each statement below
//! reads that node by its identity, and the primary key does not hold
//! `edit_end`, so a statement that steps through every version of the
//! node does more work with every card. The embedding sweep runs on every
//! write that closes a node window, which every card write does, and must
//! read only the vectors of the nodes that write closed.
//!
//! `VmStep` counts a statement's own virtual-machine steps. Page layout and
//! machine load do not move it, so it is the measure here, as in
//! `high_water_statement_work_is_flat_across_retained_history`. A
//! `FullscanStep` of zero proves nothing about a walk: an index range walk is
//! a SEARCH, not a SCAN. No test here runs `ANALYZE`, because production
//! never does.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    WorkEditPosition,
};
use hylla_storage::{CasExpectation, CasIntent, VeracityAnchor};
use rusqlite::types::Value;
use rusqlite::{Connection, StatementStatus};

use crate::apply::{
    CLOSED_WINDOW_OVERLAP_SQL, GRAFT_CARRYFORWARD_SQL, OPEN_CAS_ROW_SQL, OPEN_NODE_WINDOW_SQL,
};
use crate::reads::get_node_sql;
use crate::vector::{
    OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL, OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL,
};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// Versions the column's node holds when the measured card write starts.
const HISTORY: [usize; 3] = [300, 1_200, 2_100];

/// Each column version sits beside a card row this large, so the rows
/// interleave on disk as on a real board. Statement work does not depend on
/// the size, and a smaller body keeps the seeding inside the test timeout.
const CARD_BODY_CHARS: usize = 5_000;

/// Open embeddings in the scope when the measured card write starts.
const OPEN_EMBEDDINGS: [usize; 3] = [0, 500, 2_000];

/// A small declared width: the sweep's statement work does not depend on it.
const EMBEDDING_DIM: u32 = 8;

const COLUMN_CONTENT: &str = r#"{"kind":"column","name":"todo"}"#;

/// The work-graph statements that read the column's node on one card write,
/// each with how many times the write runs it: once for the anchor, and once
/// per batch node (the new card and the column) for the rest.
const WRITER_WALKS: [(&str, &str, i32); 4] = [
    ("open_cas_row", OPEN_CAS_ROW_SQL, 1),
    ("graft_open_carryforward", GRAFT_CARRYFORWARD_SQL, 2),
    ("reject_closed_window_overlap", CLOSED_WINDOW_OVERLAP_SQL, 2),
    ("close_open_node_window", OPEN_NODE_WINDOW_SQL, 2),
];

/// Whether `large` steps stay within a small margin of `small`. A statement
/// that does not walk history moves by a few steps of bookkeeping at most; one
/// that walks history moves by thousands between these sizes.
fn flat(small: i32, large: i32) -> bool {
    large <= small + small / 10 + 16
}

fn artifact() -> ArtifactRef {
    ArtifactRef::new(hylla_model::WORK_ARTIFACT_ID, hylla_model::WORK_BRANCH).expect("artifact")
}

fn column_id(artifact: &ArtifactRef) -> NodeId {
    NodeIdBuilder::new(artifact).segment("column-todo").build()
}

fn row(
    artifact: &ArtifactRef,
    id: NodeId,
    kind: &str,
    name: String,
    content: String,
    version: i64,
) -> Node {
    Node {
        core: NodeCore {
            id,
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: name.into(),
            locator: None,
            content: Some(content),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(version)),
        axes: WorkEditPosition::windows(SnapshotWindow::open(Snapshot::new(version)))
            .expect("work edit window"),
        enrichment: None,
    }
}

fn column_row(artifact: &ArtifactRef, version: i64) -> Node {
    row(
        artifact,
        column_id(artifact),
        "work.column",
        "todo".to_owned(),
        COLUMN_CONTENT.to_owned(),
        version,
    )
}

fn card_row(artifact: &ArtifactRef, card: usize, version: i64, body: &str) -> Node {
    row(
        artifact,
        NodeIdBuilder::new(artifact)
            .segment(format!("card-{card:05}"))
            .build(),
        "work.card",
        format!("card {card}"),
        format!(r#"{{"title":"card {card}","column":"todo","body":"{card} {body}"}}"#),
        version,
    )
}

/// The board as one card write leaves it: the column's open version and how
/// many cards have landed.
struct Board {
    artifact: ArtifactRef,
    column_version: i64,
    cards: usize,
    body: String,
}

impl Board {
    fn new(body: String) -> Self {
        Self {
            artifact: artifact(),
            column_version: 1,
            cards: 0,
            body,
        }
    }

    fn scope(&self) -> Scope {
        Scope::Artifact(self.artifact.clone())
    }

    /// The column's first version, through an ordinary write.
    async fn open_column(&self, storage: &SqliteStorage) {
        storage
            .apply_work_edit(ChangeSet {
                position: WorkEditPosition {
                    edit: Snapshot::new(self.column_version),
                },
                scope: self.scope(),
                evict_file_paths: Vec::new(),
                nodes: vec![column_row(&self.artifact, self.column_version)],
                edges: Vec::new(),
            })
            .await
            .expect("the column's first version");
    }

    /// One card beside the column's next version, through an ordinary write:
    /// the history a board's card writes leave, laid down faster.
    async fn seed_card(&mut self, storage: &SqliteStorage) {
        self.column_version += 1;
        let card = card_row(&self.artifact, self.cards, self.column_version, &self.body);
        storage
            .apply_work_edit(ChangeSet {
                position: WorkEditPosition {
                    edit: Snapshot::new(self.column_version),
                },
                scope: self.scope(),
                evict_file_paths: Vec::new(),
                nodes: vec![card, column_row(&self.artifact, self.column_version)],
                edges: Vec::new(),
            })
            .await
            .expect("a card beside the column's next version");
        self.cards += 1;
    }

    /// One card write as the work graph makes it: a group create of the card,
    /// anchored on the column's open row, landing the column's next version.
    async fn write_card(&mut self, storage: &SqliteStorage) {
        let anchor = VeracityAnchor {
            expected_version_start: Snapshot::new(self.column_version),
            expected_content_hash: hylla_model::content_fingerprint(
                "work.column",
                "todo",
                Some(COLUMN_CONTENT),
                None,
            ),
        };
        self.column_version += 1;
        let card = card_row(&self.artifact, self.cards, self.column_version, &self.body);
        let card_id = card.core.id.clone();
        storage
            .apply_work_edit_forward(
                ChangeSet {
                    position: WorkEditPosition {
                        edit: Snapshot::new(self.column_version),
                    },
                    scope: self.scope(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![card, column_row(&self.artifact, self.column_version)],
                    edges: Vec::new(),
                },
                CasExpectation {
                    node_id: card_id,
                    expected_version_start: Snapshot::new(self.column_version),
                    intent: CasIntent::CreateGroup {
                        anchors: BTreeMap::from([(column_id(&self.artifact), anchor)]),
                        moves: BTreeMap::new(),
                    },
                },
                None,
                None,
            )
            .await
            .expect("a card write anchored on its column");
        self.cards += 1;
    }

    /// The scope columns plus the column's id, as each statement binds them.
    fn column_params(&self) -> Vec<Value> {
        let scope = self.scope();
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        vec![
            Value::Text(scope_kind.to_owned()),
            Value::Text(artifact_id.to_owned()),
            Value::Text(branch.to_owned()),
            Value::Text(column_id(&self.artifact).as_str().to_owned()),
        ]
    }

    fn scope_params(&self) -> Vec<Value> {
        let mut params = self.column_params();
        params.truncate(3);
        params
    }
}

/// SQLite's plan for `sql` under `params`, one detail line per step.
fn plan(conn: &Connection, sql: &str, params: &[Value]) -> Result<Vec<String>, SqliteError> {
    let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
    let lines = statement
        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
            row.get::<_, String>(3)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(lines)
}

/// `sql` run once on a statement of its own, so the connection's statement
/// cache is never touched: the rows it read, its steps and its full-scan
/// steps. `first_only` stops after one row, as a caller that reads one row
/// does.
fn run_alone(
    conn: &Connection,
    sql: &str,
    params: &[Value],
    first_only: bool,
) -> Result<(usize, i32, i32), SqliteError> {
    let mut statement = conn.prepare(sql)?;
    let mut read = 0;
    {
        let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
        while rows.next()?.is_some() {
            read += 1;
            if first_only {
                break;
            }
        }
    }
    Ok((
        read,
        statement.get_status(StatementStatus::VmStep),
        statement.get_status(StatementStatus::FullscanStep),
    ))
}

/// Versions of the column's node, open and closed.
fn column_versions(conn: &Connection, params: &[Value]) -> Result<i64, SqliteError> {
    Ok(conn.query_row(
        "SELECT count(node_id) FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
        rusqlite::params_from_iter(params.iter()),
        |row| row.get(0),
    )?)
}

/// One statement's work on one measured write.
#[derive(Debug)]
struct Work {
    statement: &'static str,
    runs: i32,
    vm_steps: i32,
    fullscan_steps: i32,
    plan: Vec<String>,
}

/// Every statement a card write runs to read its column's node steps the
/// same work whatever the column's history. Fails while one walks every
/// version of the node.
#[tokio::test]
async fn column_history_reads_of_a_card_write_are_flat_across_card_history() {
    use rusqlite::StatementStatus::{FullscanStep, Run, VmStep};

    let dir = tempfile::tempdir().expect("scratch dir");
    let storage = SqliteStorage::open_local(
        dir.path().join("work.db"),
        hylla_model::GraphRole::Work,
        None,
    )
    .await
    .expect("open");
    storage.ensure_schema().await.expect("schema");
    // The board's own indexes and triggers, as a WorkGraph opens them, so a
    // fix placed there is seen here.
    storage
        .ensure_work_receipt_schema()
        .await
        .expect("work schema");
    let mut board = Board::new("word ".repeat(CARD_BODY_CHARS / 5));
    board.open_column(&storage).await;
    let params = board.column_params();

    let mut measured: Vec<(usize, Vec<Work>)> = Vec::new();
    for history in HISTORY {
        // The warm-up card write below lands the last version before the
        // measured one, and caches every statement the measured write runs.
        while board.cards + 2 < history {
            board.seed_card(&storage).await;
        }
        board.write_card(&storage).await;
        {
            let conn = storage.conn.connection().await;
            assert_eq!(
                column_versions(&conn, &params).expect("count the column's versions"),
                i64::try_from(history).expect("small"),
                "the measured write starts with {history} versions of the column"
            );
            for (name, sql, _) in WRITER_WALKS {
                let statement = conn.prepare_cached(sql).expect("cached statement");
                // A statement prepared just now has never run: it would mean
                // the cache dropped it, and the reading below would be short.
                assert!(
                    statement.get_status(Run) > 0,
                    "history={history}: {name} must be the cached statement the warm-up write ran"
                );
                for status in [Run, VmStep, FullscanStep] {
                    statement.reset_status(status);
                }
            }
        }

        board.write_card(&storage).await;

        let mut works = Vec::new();
        {
            let conn = storage.conn.connection().await;
            let mut overlap_params = params.clone();
            overlap_params.push(Value::Integer(board.column_version + 1));
            overlap_params.push(Value::Null);
            for (name, sql, runs) in WRITER_WALKS {
                let statement = conn.prepare_cached(sql).expect("cached statement");
                let bound = if sql == CLOSED_WINDOW_OVERLAP_SQL {
                    &overlap_params
                } else {
                    &params
                };
                works.push(Work {
                    statement: name,
                    runs: statement.get_status(Run),
                    vm_steps: statement.get_status(VmStep),
                    fullscan_steps: statement.get_status(FullscanStep),
                    plan: plan(&conn, sql, bound).expect("plan"),
                });
                assert_eq!(
                    works.last().expect("just pushed").runs,
                    runs,
                    "history={history}: {name} must run {runs} times on one card write; \
                     a statement evicted and prepared again reads short"
                );
            }
            // The column guard's read runs on the reader with a statement of
            // its own, so its text runs here alone on the same data.
            let sql = get_node_sql();
            let (read, vm_steps, fullscan_steps) =
                run_alone(&conn, &sql, &params, true).expect("the guard's read");
            assert_eq!(read, 1, "history={history}: the guard reads the open row");
            works.push(Work {
                statement: "get_node",
                runs: 1,
                vm_steps,
                fullscan_steps,
                plan: plan(&conn, &sql, &params).expect("plan"),
            });
        }
        let head = storage
            .get_node(&board.scope(), &column_id(&board.artifact))
            .await
            .expect("the guard's read itself");
        assert_eq!(
            head.version.version_start.value(),
            board.column_version,
            "the measured text answers what the read answers"
        );
        for work in &works {
            eprintln!(
                "write_cost history={history} statement={} runs={} vm_steps={} \
                 fullscan_steps={} plan={:?}",
                work.statement, work.runs, work.vm_steps, work.fullscan_steps, work.plan
            );
        }
        measured.push((history, works));
    }

    let table: Vec<String> = measured
        .iter()
        .flat_map(|(history, works)| {
            works.iter().map(move |work| {
                format!(
                    "history={history} {} vm_steps={} plan={:?}",
                    work.statement, work.vm_steps, work.plan
                )
            })
        })
        .collect();
    let (smallest, largest) = (&measured[0].1, &measured[measured.len() - 1].1);
    let grown: Vec<String> = smallest
        .iter()
        .zip(largest)
        .filter(|(small, large)| !flat(small.vm_steps, large.vm_steps))
        .map(|(small, large)| {
            format!(
                "{}: {} steps at {} versions, {} at {}",
                small.statement, small.vm_steps, HISTORY[0], large.vm_steps, HISTORY[2]
            )
        })
        .collect();
    assert!(
        grown.is_empty(),
        "a card write's reads of its column's node must not grow with the column's history.\n\
         grew: {grown:#?}\nall: {table:#?}"
    );
    for (history, works) in &measured {
        for work in works {
            assert!(
                work.plan
                    .iter()
                    .filter(|line| line.contains(" nodes"))
                    .all(|line| line.starts_with("SEARCH")),
                "history={history}: {} must seek its rows, never scan the table: {:?}",
                work.statement,
                work.plan
            );
        }
    }
}

/// One sweep statement's name, runs, steps and plan on the measured write.
type SweepWork = (&'static str, i32, i32, Vec<String>);

/// The sweep's two reads, as the write runs them through the statement cache.
const SWEEP_READS: [(&str, &str); 2] = [
    (
        "open_embedding_windows_with_bounding_node",
        OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL,
    ),
    (
        "open_embeddings_without_live_node",
        OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL,
    ),
];

/// Opens one content vector per id at `version`, by direct SQL: the vectors a
/// board's embedded cards hold, laid down faster than embedding them would.
async fn open_vectors(storage: &SqliteStorage, board: &Board, ids: Vec<String>, version: i64) {
    let scope_params = board.scope_params();
    storage
        .conn
        .with_conn(move |conn| {
            let mut insert = conn.prepare(
                "INSERT INTO node_embeddings
                     (scope_kind, artifact_id, branch, node_id, facet, embedding, version_start)
                 VALUES (?1, ?2, ?3, ?4, 'content', zeroblob(?5), ?6)",
            )?;
            for id in &ids {
                insert.execute(rusqlite::params![
                    scope_params[0],
                    scope_params[1],
                    scope_params[2],
                    id,
                    4 * EMBEDDING_DIM,
                    version,
                ])?;
            }
            Ok(())
        })
        .await
        .expect("open vectors");
}

/// The column's vector windows, oldest first.
fn column_vectors(conn: &Connection, board: &Board) -> Vec<(i64, Option<i64>)> {
    let mut statement = conn
        .prepare(
            "SELECT version_start, version_end FROM node_embeddings
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
             ORDER BY version_start",
        )
        .expect("the column's vectors");
    statement
        .query_map(
            rusqlite::params_from_iter(board.column_params().iter()),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("the column's vector rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("a column vector row")
}

/// The embedding sweep a card write runs steps the same work however many
/// vectors the scope holds. Fails while the sweep reads every open embedding
/// of the scope.
///
/// Measures the real call: the sweep runs its reads through the connection's
/// statement cache, so after a warm-up write this resets each cached
/// statement's counters, runs one card write, and reads back the work that
/// write's own sweep did.
#[tokio::test]
async fn the_embedding_sweep_of_a_card_write_is_flat_across_open_embeddings() {
    use rusqlite::StatementStatus::{FullscanStep, Run, VmStep};

    let mut measured: Vec<(usize, Vec<SweepWork>)> = Vec::new();
    for open in OPEN_EMBEDDINGS {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(EMBEDDING_DIM).expect("non-zero"))
            .expect("declare the vector width");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let mut board = Board::new("a short card".to_owned());
        let embedded: Vec<Node> = (0..open)
            .map(|card| Node {
                core: NodeCore {
                    kind: "work.card".into(),
                    ..card_row(&board.artifact, card, board.column_version, &board.body).core
                },
                version: SnapshotWindow::open(Snapshot::new(board.column_version)),
                axes: hylla_model::WorkEditPosition::windows(SnapshotWindow::open(Snapshot::new(
                    board.column_version,
                )))
                .expect("Work bystander window"),
                enrichment: None,
            })
            .collect();
        board.cards = open;
        let mut ids: Vec<String> = embedded
            .iter()
            .map(|node| node.core.id.as_str().to_owned())
            .collect();
        if !embedded.is_empty() {
            storage
                .apply_work_edit(ChangeSet {
                    position: hylla_model::WorkEditPosition {
                        edit: Snapshot::new(board.column_version),
                    },
                    scope: board.scope(),
                    evict_file_paths: Vec::new(),
                    nodes: embedded,
                    edges: Vec::new(),
                })
                .await
                .expect("independent Work embedding bystanders");
        }
        board.open_column(&storage).await;
        // The column holds a vector too, so the warm-up write's sweep has an
        // orphan to close and caches both of its reads.
        ids.push(column_id(&board.artifact).as_str().to_owned());
        let first_open = board.column_version;
        open_vectors(&storage, &board, ids, first_open).await;

        board.write_card(&storage).await;
        {
            let conn = storage.conn.connection().await;
            for (name, sql) in SWEEP_READS {
                let statement = conn.prepare_cached(sql).expect("cached statement");
                // A statement prepared just now has never run: the cache
                // dropped it, and the reading below would be short.
                assert!(
                    statement.get_status(Run) > 0,
                    "open={open}: {name} must be the cached statement the warm-up write ran"
                );
                for status in [Run, VmStep, FullscanStep] {
                    statement.reset_status(status);
                }
            }
        }

        // A vector for the column's current version, so the measured write's
        // sweep has an orphan of its own to close.
        let second_open = board.column_version;
        open_vectors(
            &storage,
            &board,
            vec![column_id(&board.artifact).as_str().to_owned()],
            second_open,
        )
        .await;

        board.write_card(&storage).await;

        let conn = storage.conn.connection().await;
        assert_eq!(
            column_vectors(&conn, &board),
            vec![
                (first_open, Some(second_open)),
                (second_open, Some(board.column_version)),
            ],
            "open={open}: each write's sweep closed the column's vector with its window"
        );
        let identity_params = board.column_params();
        let mut works = Vec::new();
        for (name, sql) in SWEEP_READS {
            let statement = conn.prepare_cached(sql).expect("cached statement");
            let work = (
                name,
                statement.get_status(Run),
                statement.get_status(VmStep),
                plan(&conn, sql, &identity_params).expect("plan"),
            );
            assert_eq!(
                work.1, 1,
                "open={open}: {name} runs once, for the one identity the write closed; \
                 a statement evicted and prepared again reads short"
            );
            eprintln!(
                "write_cost open_embeddings={open} statement={name} runs={} vm_steps={} \
                 plan={:?}",
                work.1, work.2, work.3
            );
            works.push(work);
        }
        measured.push((open, works));
    }

    fn total(works: &[SweepWork]) -> i32 {
        works.iter().map(|work| work.2).sum()
    }
    let (none, most) = (&measured[0], &measured[measured.len() - 1]);
    assert!(
        flat(total(&none.1), total(&most.1)),
        "a card write's embedding sweep must not grow with the scope's open vectors: \
         {} steps at {} open, {} at {}.\nall: {measured:#?}",
        total(&none.1),
        none.0,
        total(&most.1),
        most.0
    );
}
