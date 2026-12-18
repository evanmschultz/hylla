//! Corpus HEAD is a projection of the current windows, not of the last publish.
//! All writers (including abandon and in-place endpoint relinks) change the same
//! two tables. Keep the projection in their transaction, never on a poll.

use hylla_model::Scope;
use hylla_storage::GraphHead;
use rusqlite::{Connection, OptionalExtension};

use crate::conn::ReadSteps;
use crate::schema::{begin_checked_write, objects_current, trigger_sql};
use crate::window::{Layout, open, push_edge_endpoint_visibility};
use crate::{SqliteError, SqliteStorage, StoreRole, scope_columns};

const TABLE: &str = concat!(
    "CREATE TABLE IF NOT EXISTS corpus_head_counts(
    uuid TEXT NOT NULL UNIQUE ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
    node_count INTEGER NOT NULL, edge_count INTEGER NOT NULL,
    PRIMARY KEY(scope_kind,artifact_id,branch)) WITHOUT ROWID;"
);
const FIELDS: &str = "scope_kind,artifact_id,branch,node_count,edge_count";
const KEY: &str = "scope_kind,artifact_id,branch";
// The empty kind cannot name either a corpus or an artifact scope.
const TOTAL: &str = "scope_kind='' AND artifact_id='' AND branch=''";

// A reserved key, distinct from the global total. The marker exists only
// inside the caller's write transaction. Errors roll back it and the inserts.
const BULK: &str = "scope_kind='' AND artifact_id='fresh' AND branch=''";

pub(crate) fn write_fresh(
    tx: &Connection,
    scope: &crate::apply::LayoutScope<'_>,
    batch: &hylla_model::ChangeSet,
    insert: impl FnOnce() -> Result<(), SqliteError>,
) -> Result<(), SqliteError> {
    debug_assert!(!tx.is_autocommit());
    tx.execute(
        &format!("INSERT INTO corpus_head_counts({FIELDS}) VALUES('','fresh','',0,0)"),
        [],
    )?;
    insert()?;
    tx.execute(&format!("DELETE FROM corpus_head_counts WHERE {BULK}"), [])?;
    tx.execute(
        &format!("INSERT INTO corpus_head_counts({FIELDS}) VALUES(?1,?2,?3,?4,?5)"),
        (
            scope.scope_kind,
            scope.artifact_id,
            scope.branch,
            i64::try_from(batch.nodes.len()).expect("a Vec fits in isize"),
            i64::try_from(batch.edges.len()).expect("a Vec fits in isize"),
        ),
    )?;
    Ok(())
}

// Close/reopen seeks only open incident edges; deletion still needs the full
// endpoint indexes to remove historical edges as well.
fn indexes(layout: Layout) -> String {
    let open = open(layout, "");
    format!("CREATE INDEX IF NOT EXISTS idx_nodes_head_scope ON nodes({KEY},snapshot_start) WHERE {open};
        CREATE INDEX IF NOT EXISTS idx_edges_head_scope ON edges({KEY},snapshot_start) WHERE {open};
        CREATE INDEX IF NOT EXISTS idx_nodes_head_global ON nodes(snapshot_start) WHERE {open};
        CREATE INDEX IF NOT EXISTS idx_edges_head_global ON edges(snapshot_start) WHERE {open};
        CREATE INDEX IF NOT EXISTS idx_edges_head_from ON edges(from_row) WHERE {open};
        CREATE INDEX IF NOT EXISTS idx_edges_head_to ON edges(to_row) WHERE {open};")
}

fn visible_edges(layout: Layout) -> String {
    let mut clauses = vec![open(layout, "edges.")];
    push_edge_endpoint_visibility(layout, &mut clauses, &mut Vec::new(), None);
    clauses.join(" AND ")
}

// Recount from the reader predicate, independently of the incremental deltas.
fn recount(layout: Layout) -> String {
    let nodes = open(layout, "");
    let edges = visible_edges(layout);
    format!(
        "WITH counts AS (
        SELECT {KEY}, sum(n) AS node_count, sum(e) AS edge_count FROM (
            SELECT {KEY}, count(*) n, 0 e FROM nodes WHERE {nodes} GROUP BY {KEY}
            UNION ALL SELECT {KEY}, 0, count(*) FROM edges WHERE {edges} GROUP BY {KEY}
        ) GROUP BY {KEY})
        SELECT * FROM counts UNION ALL
        SELECT '', '', '', coalesce(sum(node_count),0), coalesce(sum(edge_count),0) FROM counts"
    )
}

// A migration rebuilding nodes or edges must drop these triggers first and
// reinstall them with a recount in the same transaction (card 02bace83).
fn triggers(layout: Layout) -> Vec<(String, String)> {
    let mut definitions = Vec::new();
    let mut add = |name: String, event: &str, body: &str| {
        let sql = format!("CREATE TRIGGER {name} {event} BEGIN {body} END");
        definitions.push((name, sql));
    };
    for (event, nodes, edges) in [
        ("INSERT", "NEW.node_count", "NEW.edge_count"),
        (
            "UPDATE",
            "NEW.node_count-OLD.node_count",
            "NEW.edge_count-OLD.edge_count",
        ),
    ] {
        add(format!("head_total_{event}"),
            &format!("AFTER {event} ON corpus_head_counts WHEN NEW.scope_kind<>''"),
            &format!("UPDATE corpus_head_counts SET node_count=node_count+{nodes}, edge_count=edge_count+{edges} WHERE {TOTAL};
                DELETE FROM corpus_head_counts WHERE scope_kind=NEW.scope_kind AND artifact_id=NEW.artifact_id
                AND branch=NEW.branch AND node_count=0 AND edge_count=0;"));
    }
    let visible = visible_edges(layout);
    for (row, when, action, delta) in [
        ("OLD", "BEFORE", "DELETE", -1),
        ("NEW", "AFTER", "INSERT", 1),
    ] {
        let key = format!("{row}.scope_kind,{row}.artifact_id,{row}.branch");
        // Most rows hit an existing scope. Generate a UUID only on a miss.
        // changes() observes the preceding UPDATE, not its nested total trigger.
        let adjust = |column: &str, nodes: i32, edges: i32| {
            format!(
            "UPDATE corpus_head_counts SET {column}={column}+({delta}) WHERE ({KEY})=({key});
             INSERT INTO corpus_head_counts({FIELDS}) SELECT {key},{nodes},{edges} WHERE changes()=0;"
        )
        };
        let own = adjust("node_count", delta, 0);
        let node_delta = format!("{own}
            INSERT INTO corpus_head_counts({FIELDS}) SELECT {KEY},0,{delta}*count(*) FROM (
                SELECT {KEY} FROM edges INDEXED BY idx_edges_head_from WHERE from_row={row}.uuid AND {visible}
                UNION ALL
                SELECT {KEY} FROM edges INDEXED BY idx_edges_head_to WHERE to_row={row}.uuid
                    AND from_row IS NOT {row}.uuid AND {visible}
            ) GROUP BY {KEY}
            ON CONFLICT({KEY}) DO UPDATE SET edge_count=edge_count+excluded.edge_count;");
        let edge_delta = adjust("edge_count", 0, delta);
        // BEFORE DELETE still sees the node. The existing AFTER DELETE cascade
        // sees a missing binding and cannot debit those edges a second time.
        // Only the outgoing arm counts a self-loop, under the edge’s own scope.
        for (table, identity, predicate, body) in [
            (
                "nodes",
                "uuid",
                open(layout, &format!("{row}.")),
                &node_delta,
            ),
            (
                "edges",
                "from_row,to_row",
                visible.replace("edges.", &format!("{row}.")),
                &edge_delta,
            ),
        ] {
            let gate = if action == "INSERT" {
                format!("NOT EXISTS(SELECT 1 FROM corpus_head_counts WHERE {BULK}) AND ")
            } else {
                String::new()
            };
            add(
                format!("head_{table}_{action}"),
                &format!("{when} {action} ON {table} WHEN {gate}{predicate}"),
                body,
            );
            // Upserts name snapshot_end even when nothing changed. Test null-safe
            // equality before entering the incident-edge or endpoint lookups.
            let columns = format!("{KEY},snapshot_end,{identity}");
            let changed = columns
                .split(',')
                .map(|c| format!("OLD.{c} IS NOT NEW.{c}"))
                .collect::<Vec<_>>()
                .join(" OR ");
            add(
                format!("head_{table}_update_{row}"),
                &format!("{when} UPDATE OF {columns} ON {table} WHEN ({changed}) AND {predicate}"),
                body,
            );
        }
    }
    definitions
}

pub(crate) fn current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    if !objects_current(conn, TABLE)?
        || !crate::schema::has_column(conn, "corpus_head_counts", "uuid")?
        || !objects_current(conn, &indexes(layout))?
    {
        return Ok(false);
    }
    for (name, sql) in triggers(layout) {
        if trigger_sql(conn, &name)?.as_ref() != Some(&sql) {
            return Ok(false);
        }
    }
    Ok(conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM corpus_head_counts WHERE {TOTAL})"),
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn ensure(conn: &mut Connection, layout: Layout) -> Result<(), SqliteError> {
    if current(conn, layout)? {
        return Ok(());
    }
    let (tx, _) = begin_checked_write(conn, StoreRole::Corpus)?;
    if !current(&tx, layout)? {
        let definitions = triggers(layout);
        for (name, _) in &definitions {
            tx.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}"))?;
        }
        // A pre-UUID projection is disposable. Rebuild only this derived table,
        // inside the same transaction as its backfill and trigger replacement.
        if objects_current(&tx, TABLE)?
            && !crate::schema::has_column(&tx, "corpus_head_counts", "uuid")?
        {
            tx.execute_batch("DROP TABLE corpus_head_counts")?;
        }
        tx.execute_batch(TABLE)?;
        tx.execute_batch(&indexes(layout))?;
        tx.execute_batch("DELETE FROM corpus_head_counts")?;
        tx.execute(
            &format!(
                "INSERT INTO corpus_head_counts({FIELDS}) {}",
                recount(layout)
            ),
            [],
        )?;
        for (_, sql) in definitions {
            tx.execute_batch(&sql)?;
        }
    }
    Ok(tx.commit()?)
}

impl SqliteStorage {
    /// Read-only diagnostic for a corpus opened with [`Self::open_read_only`].
    /// Unlike a poll, this scans the live graph in one consistent snapshot.
    ///
    /// # Errors
    /// Returns an error on missing projection objects, count drift or a database error.
    pub async fn check_corpus_head_counts(&self) -> Result<(), SqliteError> {
        let layout = self.layout();
        self.conn
            .with_read(move |conn| {
                if !current(conn, layout)? {
                    return Err(SqliteError::HeadCountsMissing);
                }
                let sql = format!(
                    "WITH expected AS ({}) SELECT EXISTS(
                SELECT * FROM expected EXCEPT SELECT {FIELDS} FROM corpus_head_counts)
                OR EXISTS(SELECT {FIELDS} FROM corpus_head_counts EXCEPT SELECT * FROM expected)",
                    recount(layout)
                );
                if conn.query_row(&sql, [], |r| r.get::<_, bool>(0))? {
                    return Err(SqliteError::CorruptRow("corpus HEAD count drift".into()));
                }
                Ok(())
            })
            .await
    }
}

pub(crate) fn read(
    conn: &Connection,
    layout: Layout,
    scope: Option<&Scope>,
    steps: &ReadSteps,
) -> Result<GraphHead, SqliteError> {
    let (suffix, filter) = if scope.is_some() {
        (
            "scope",
            " AND scope_kind=?1 AND artifact_id=?2 AND branch=?3",
        )
    } else {
        ("global", "")
    };
    let open = open(layout, "");
    let sql = format!("SELECT coalesce(c.node_count,0),coalesce(c.edge_count,0),
        coalesce((SELECT max(snapshot_start) FROM nodes INDEXED BY idx_nodes_head_{suffix} WHERE {open}{filter}),0),
        coalesce((SELECT max(snapshot_start) FROM edges INDEXED BY idx_edges_head_{suffix} WHERE {open}{filter}),0)
        FROM (SELECT 1 FROM corpus_head_counts WHERE {TOTAL}) AS ready
        LEFT JOIN corpus_head_counts c ON c.scope_kind=?1 AND c.artifact_id=?2 AND c.branch=?3");
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(_) if !current(conn, layout)? => return Err(SqliteError::HeadCountsMissing),
        Err(err) => return Err(err.into()),
    };
    let key = scope.map_or(("", "", ""), scope_columns);
    let (nodes, edges, n, e): (i64, i64, i64, i64) = stmt
        .query_row(key, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?
        .ok_or(SqliteError::HeadCountsMissing)?;
    steps.add(&stmt);
    Ok(GraphHead {
        node_count: crate::reads::row_count(nodes)?,
        edge_count: crate::reads::row_count(edges)?,
        max_snapshot: n.max(e),
    })
}
