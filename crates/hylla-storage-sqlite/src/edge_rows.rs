//! The statements that write the validity window of an `edges` row.
//!
//! A production statement that inserts or upserts an edge row version, closes
//! or reopens its window, re-stamps a window bound, or deletes row versions
//! selected by their window is spelled here. The callers keep their guards,
//! their parameters and their error mapping. Migrations spell their own.
//!
//! Each statement's text is load-bearing, byte for byte, for the reasons given
//! in [`crate::window`]. Two statements that differ only in spacing are kept
//! apart on purpose: where a caller runs them through the statement cache, each
//! text is its own entry.

use crate::window::{PerLayout, per_layout};

/// Inserts a working edge row with an open window. `advance`'s
/// `execute_edge_plan` runs it uncached for an edge open and maps a unique
/// violation.
pub(crate) const INSERT_WORKING_SQL: &str = "INSERT INTO edges
                    (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
                     algo_provenance, confidence, confidence_tier, veracity, snapshot_start, snapshot_end,
                     span_ordinal, span_start, span_end)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?14, ?15)";

const COLUMNS: &str = "scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
             algo_provenance, confidence, confidence_tier, veracity, snapshot_start, snapshot_end,
             span_ordinal, span_start, span_end";
const CONFLICT: &str = "ON CONFLICT (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
         DO UPDATE SET
            algo_provenance = excluded.algo_provenance,
            confidence = excluded.confidence,
            confidence_tier = excluded.confidence_tier,
            veracity = excluded.veracity,
            snapshot_end = excluded.snapshot_end,
            span_ordinal = excluded.span_ordinal,
            span_start = excluded.span_start,
            span_end = excluded.span_end";

/// Rows per statement when a scope that holds no edge row is written. The
/// statement binds every column of every row, so this times the column count
/// stays inside SQLite's bound-parameter limit, as
/// [`crate::node_rows::FRESH_NODE_ROWS`] does.
pub(crate) const FRESH_EDGE_ROWS: usize = 500;

/// Bound columns per incoming edge. Endpoint UUIDs are derived, never bound.
pub(crate) const EDGE_COLUMNS: usize = 16;

/// Jump from one scope prefix of the node identity index to the next. A scope
/// can exist before its artifact head, and neither endpoint need share the
/// edge's scope. Reading one row per scope avoids walking all node history.
const SCOPES: &str = "scopes(scope_kind, artifact_id, branch) AS MATERIALIZED (
    SELECT scope_kind, artifact_id, branch FROM
      (SELECT scope_kind, artifact_id, branch FROM nodes ORDER BY scope_kind, artifact_id, branch LIMIT 1)
    UNION ALL
    SELECT n.scope_kind, n.artifact_id, n.branch FROM scopes s CROSS JOIN nodes n
     WHERE n.rowid = (SELECT rowid FROM nodes WHERE (scope_kind, artifact_id, branch) >
                       (s.scope_kind, s.artifact_id, s.branch)
                      ORDER BY scope_kind, artifact_id, branch LIMIT 1))";

fn endpoint_row(column: &str) -> String {
    format!(
        "(SELECT n.uuid FROM scopes s CROSS JOIN nodes n
          WHERE n.scope_kind = s.scope_kind AND n.artifact_id = s.artifact_id AND n.branch = s.branch
            AND n.node_id = e.{column} AND n.snapshot_start <= e.snapshot_start
            AND (n.snapshot_end IS NULL OR e.snapshot_start < n.snapshot_end)
          ORDER BY n.snapshot_start DESC LIMIT 1)"
    )
}

fn corpus_edge_insert(values: &str) -> String {
    format!(
        "WITH RECURSIVE incoming({COLUMNS}) AS (VALUES {values}), {SCOPES}
             INSERT INTO edges ({COLUMNS}, from_row, to_row)
             SELECT e.*, {}, {} FROM incoming e WHERE true",
        endpoint_row("from_id"),
        endpoint_row("to_id")
    )
}

pub(crate) fn working_edge_insert_sql(role: crate::StoreRole) -> &'static str {
    static CORPUS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        corpus_edge_insert(
            "(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, NULL, ?13, ?14, ?15)",
        )
    });
    match role {
        crate::StoreRole::Corpus => &CORPUS,
        crate::StoreRole::Work => INSERT_WORKING_SQL,
    }
}

pub(crate) fn edge_upsert_rows_sql(role: crate::StoreRole, rows: usize) -> String {
    let row = format!("({})", vec!["?"; EDGE_COLUMNS].join(", "));
    let values = vec![row; rows].join(", ");
    match role {
        crate::StoreRole::Work => {
            format!("INSERT INTO edges ({COLUMNS}) VALUES {values} {CONFLICT}")
        }
        crate::StoreRole::Corpus => format!(
            "{} {CONFLICT}, from_row = excluded.from_row, to_row = excluded.to_row",
            corpus_edge_insert(&values)
        ),
    }
}

pub(crate) fn cached_edge_sql(role: crate::StoreRole, full: bool) -> &'static str {
    use crate::StoreRole::{Corpus, Work};
    use std::sync::LazyLock;
    static CORPUS_ONE: LazyLock<String> = LazyLock::new(|| edge_upsert_rows_sql(Corpus, 1));
    static CORPUS_FULL: LazyLock<String> =
        LazyLock::new(|| edge_upsert_rows_sql(Corpus, FRESH_EDGE_ROWS));
    static WORK_ONE: LazyLock<String> = LazyLock::new(|| edge_upsert_rows_sql(Work, 1));
    static WORK_FULL: LazyLock<String> =
        LazyLock::new(|| edge_upsert_rows_sql(Work, FRESH_EDGE_ROWS));
    match (role, full) {
        (Corpus, false) => &CORPUS_ONE,
        (Corpus, true) => &CORPUS_FULL,
        (Work, false) => &WORK_ONE,
        (Work, true) => &WORK_FULL,
    }
}

/// Closes the open window of an edge incident to an evicted node, at the
/// batch's close point. `apply`'s `close_incident_edges` runs it cached and
/// counts the close itself.
pub(crate) const CLOSE_AT_EVICT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
             WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
               AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
               AND snapshot_start = ?9 AND ",
    w::open!()
));

/// Closes an edge's open prior window at the incoming row's start.
/// `apply`'s `close_open_edge_window` runs it cached and reports one close.
pub(crate) const CLOSE_AT_APPLY_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
           AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
           AND snapshot_start = ?9 AND ",
    w::open!()
));

/// Closes an edge's open window at a working snapshot, with no successor row.
/// `advance`'s `execute_edge_plan` runs it uncached for an edge close and
/// reports one close.
pub(crate) const CLOSE_AT_ADVANCE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND from_id = ?5 AND to_id = ?6 AND edge_family = ?7 AND relation_kind = ?8
                   AND snapshot_start = ?9 AND ",
    w::open!()
));

/// Re-stamps the start of every open working edge row of one band to the next
/// committed point. `promote`'s `promote_working` runs it uncached through
/// `returned_rows` and counts the returned rows.
pub(crate) const PROMOTE_OPEN_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_start = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND snapshot_start > ?5 AND snapshot_start < ?6
                   AND ",
    w::open!(),
    "
                 RETURNING 1"
));

/// Re-stamps a working close of a pre-session committed edge row forward to
/// the next committed point. `promote`'s `promote_working` runs it uncached
/// through `returned_rows` and counts the returned rows.
pub(crate) const PROMOTE_PRE_SESSION_CLOSE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (snapshot_start % ?6 = 0 OR snapshot_start < ?6)
                   AND snapshot_end > ?5 AND snapshot_end < ?1 AND ",
    w::not_open_end!(),
    "
                 RETURNING 1"
));

/// Deletes the closed working edge rows of one band. `promote`'s
/// `promote_working` runs it uncached through `returned_rows` and counts the
/// returned rows.
pub(crate) const DELETE_WORKING_RESIDUE_SQL: PerLayout = per_layout!(|w| concat!(
    "DELETE FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_start > ?4 AND snapshot_start < ?5
                   AND ",
    w::closed!(),
    // The unary `+` keeps the guard off the closed rows' index, so the
    // delete seeks the band's starts, never every closed row of the scope.
    " AND +",
    w::not_open_end!(),
    "
                 RETURNING 1"
));

/// EDGE counterpart of [`crate::node_rows::REOPEN_GUARDED_SQL`]: re-opens a
/// committed incident edge a Structural-CAS+evict crash sweep closed into the
/// working band (`snapshot_end` at the working `batch_version`), guarded by the
/// SAME `NOT EXISTS` conflict predicate so a committed-DELETED edge is never
/// resurrected. UNALIASED UPDATE target (SQLite); the correlated `later` subquery
/// references the outer row by the bare table name `edges`. Params
/// `(scope_kind, artifact_id, branch, SCALE)`.
pub(crate) const REOPEN_EDGE_GUARDED_SQL: PerLayout = per_layout!(|w| {
    concat!(
    "UPDATE edges SET snapshot_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (snapshot_start % ?4 = 0 OR snapshot_start < ?4)
       AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end >= ?4 AND snapshot_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM edges AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.from_id = edges.from_id AND later.to_id = edges.to_id
              AND later.edge_family = edges.edge_family AND later.relation_kind = edges.relation_kind
              AND (
                  (",
    w::open!("later."),
    " AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > edges.snapshot_start)
                  OR (",
    w::closed!("later."),
    " AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > edges.snapshot_start)
              )
       )
     RETURNING 1"
)
});

/// EDGE counterpart of [`crate::node_rows::DELETE_WORKING_NODES_SQL`].
pub(crate) const DELETE_WORKING_EDGES_SQL: &str = "DELETE FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND snapshot_start >= ?4 AND snapshot_start % ?4 != 0
     RETURNING 1";

/// Deletes every edge row of one artifact scope that starts at `?3`.
/// `ingest_checkpoint`'s `invert_applied_candidate` runs it uncached to drop
/// the rows an unpublished candidate opened; the count is unused.
pub(crate) const DELETE_STARTED_AT_SQL: &str = "DELETE FROM edges
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND snapshot_start = ?3";

/// Reopens every edge row of one artifact scope whose window ends at `?3`.
/// `ingest_checkpoint`'s `invert_applied_candidate` runs it uncached to undo
/// the closes of an unpublished candidate; the count is unused.
pub(crate) const REOPEN_ENDED_AT_SQL: &str = "UPDATE edges SET snapshot_end = NULL
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND snapshot_end = ?3";
