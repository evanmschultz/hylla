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

/// The edge row write, as [`crate::node_rows::NODE_UPSERT_SQL`] is the node's.
pub(crate) const EDGE_UPSERT_SQL: &str = "INSERT INTO edges
            (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
             algo_provenance, confidence, confidence_tier, veracity, snapshot_start, snapshot_end,
             span_ordinal, span_start, span_end)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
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

/// The columns of one edge row, as [`EDGE_UPSERT_SQL`] binds them.
pub(crate) const EDGE_COLUMNS: usize = 16;

/// The edge row write for `rows` rows in one statement: the same columns and
/// the same conflict rule as [`EDGE_UPSERT_SQL`], whose text it is built from.
pub(crate) fn edge_upsert_rows_sql(rows: usize) -> String {
    let (head, rest) = EDGE_UPSERT_SQL
        .split_once("VALUES (")
        .expect("the edge write names its values");
    let (_, conflict) = rest
        .split_once(')')
        .expect("the edge write closes its values");
    let row = format!("({})", vec!["?"; EDGE_COLUMNS].join(", "));
    format!("{head}VALUES {}{conflict}", vec![row; rows].join(", "))
}

/// [`edge_upsert_rows_sql`] for a full chunk, built once.
pub(crate) static FULL_FRESH_EDGE_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| edge_upsert_rows_sql(FRESH_EDGE_ROWS));

/// Closes every open edge row of artifact `?2` on branch `?3` at `?1`.
/// `artifact`'s `delete_artifact` runs it uncached; the count is unused.
pub(crate) const CLOSE_OPEN_OF_ARTIFACT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
             WHERE scope_kind = 'artifact' AND artifact_id = ?2 AND branch = ?3 AND ",
    w::open!()
));

/// The node ids artifact `?A` on branch `?B` holds, in any window. The
/// statements below that splice it name those two parameters.
macro_rules! node_ids_of_artifact {
    ($artifact:literal, $branch:literal) => {
        concat!(
            "SELECT node_id FROM nodes WHERE scope_kind = 'artifact' AND artifact_id = ",
            $artifact,
            " AND branch = ",
            $branch
        )
    };
}

/// Each scope other than artifact `?1` on branch `?2` that holds an open edge
/// from or to a node of that artifact: a cross-artifact edge, or a corpus
/// concept edge. No index leads with an endpoint across scopes, so it reads
/// every edge row once. `artifact`'s `delete_artifact` runs it uncached.
pub(crate) const OPEN_FOREIGN_INCIDENT_SCOPES_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT DISTINCT scope_kind, artifact_id, branch FROM edges
             WHERE NOT (scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2)
               AND (from_id IN (",
    node_ids_of_artifact!("?1", "?2"),
    ") OR to_id IN (",
    node_ids_of_artifact!("?1", "?2"),
    ")) AND ",
    w::open!()
));

/// Closes at `?1` every open edge of scope `(?2, ?3, ?4)` from or to a node of
/// artifact `?5` on branch `?6`. `artifact`'s `delete_artifact` runs it
/// uncached once per scope [`OPEN_FOREIGN_INCIDENT_SCOPES_SQL`] names; the
/// count is unused.
pub(crate) const CLOSE_OPEN_INCIDENT_IN_SCOPE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
             WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
               AND (from_id IN (",
    node_ids_of_artifact!("?5", "?6"),
    ") OR to_id IN (",
    node_ids_of_artifact!("?5", "?6"),
    ")) AND ",
    w::open!()
));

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
