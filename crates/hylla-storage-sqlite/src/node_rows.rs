//! The statements that write the validity window of a `nodes` row.
//!
//! A production statement that inserts or upserts a node row version, closes or
//! reopens its window, re-stamps a window bound, or deletes row versions
//! selected by their window is spelled here. The callers keep their guards,
//! their parameters and their error mapping. Migrations spell their own.
//!
//! Each statement's text is load-bearing, byte for byte, for the reasons given
//! in [`crate::window`]. Two statements that differ only in spacing are kept
//! apart on purpose: where a caller runs them through the statement cache, each
//! text is its own entry.

use crate::window::{PerLayout, per_layout};

/// Inserts the first working row of an identity with an open window, its
/// enrichment columns read off the carried blob. `advance`'s
/// `insert_working_row` runs it uncached and maps a unique violation.
pub(crate) const INSERT_WORKING_SQL: &str = "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, snapshot_start, snapshot_end, enrichment_json,
             enrichment_status, review_due, review_pass, content, veracity,
             split_label_json, structural_only)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10,
             json_extract(?10, '$.status'),
             json_extract(?10, '$.review_due'),
             json_extract(?10, '$.review_pass'),
             ?11, ?12, ?13, ?14)";

/// The node row write. One text, so every row of a batch runs on the one
/// statement the connection's cache holds for it.
pub(crate) const NODE_UPSERT_SQL: &str = "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, snapshot_start, snapshot_end, enrichment_json,
             enrichment_status, review_due, review_pass, content, veracity,
             embedding_rejected, external_calls_json, split_label_json, structural_only)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
         ON CONFLICT (scope_kind, artifact_id, branch, node_id, snapshot_start) DO UPDATE SET
            kind = excluded.kind,
            name = excluded.name,
            file_path = excluded.file_path,
            locator_json = excluded.locator_json,
            snapshot_end = excluded.snapshot_end,
            enrichment_json = excluded.enrichment_json,
            enrichment_status = excluded.enrichment_status,
            review_due = excluded.review_due,
            review_pass = excluded.review_pass,
            content = excluded.content,
            veracity = excluded.veracity,
            embedding_rejected = excluded.embedding_rejected,
            external_calls_json = excluded.external_calls_json,
            split_label_json = excluded.split_label_json,
            structural_only = excluded.structural_only";

/// Rows per statement when a scope that holds no node row is written. The
/// statement binds every column of every row, so this times the column count
/// stays inside SQLite's bound-parameter limit, which a test checks.
pub(crate) const FRESH_NODE_ROWS: usize = 500;

/// The columns of one node row, as [`NODE_UPSERT_SQL`] binds them.
pub(crate) const NODE_COLUMNS: usize = 20;

/// The node row write for `rows` rows in one statement: the same columns and
/// the same conflict rule as [`NODE_UPSERT_SQL`], whose text it is built from.
pub(crate) fn node_upsert_rows_sql(rows: usize) -> String {
    let (head, rest) = NODE_UPSERT_SQL
        .split_once("VALUES (")
        .expect("the node write names its values");
    let (_, conflict) = rest
        .split_once(')')
        .expect("the node write closes its values");
    let row = format!("({})", vec!["?"; NODE_COLUMNS].join(", "));
    format!("{head}VALUES {}{conflict}", vec![row; rows].join(", "))
}

/// [`node_upsert_rows_sql`] for a full chunk, built once.
pub(crate) static FULL_FRESH_NODE_SQL: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| node_upsert_rows_sql(FRESH_NODE_ROWS));

/// Closes every open row of artifact `?2` on branch `?3` at `?1`.
/// `artifact`'s `delete_artifact` runs it uncached; the count is unused.
pub(crate) const CLOSE_OPEN_OF_ARTIFACT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = 'artifact' AND artifact_id = ?2 AND branch = ?3 AND ",
    w::open!()
));

/// Closes the open window of a node whose path is evicted, at the batch's
/// close point. `apply`'s `evict_paths` runs it cached and counts the close
/// itself.
pub(crate) const CLOSE_AT_EVICT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND node_id = ?5 AND snapshot_start = ?6 AND ",
    w::open!()
));

/// Closes a node's open prior window at the incoming row's start.
/// `apply`'s `close_open_node_window` runs it cached and reports one close.
pub(crate) const CLOSE_AT_APPLY_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
         WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
           AND snapshot_start = ?6 AND ",
    w::open!()
));

/// Closes a node's open window at a working snapshot. `advance`'s
/// `execute_plan` runs it uncached for a close and for a first edit, and
/// reports one close for each.
pub(crate) const CLOSE_AT_ADVANCE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
                   AND snapshot_start = ?6 AND ",
    w::open!()
));

/// Moves the start of a node's open working row to a later working snapshot
/// and rewrites its content columns, with no new row. A non-NULL `?12` is the
/// row's enrichment blob marked `review_due`, written with its column; NULL
/// leaves the enrichment columns as they are. `advance`'s `execute_plan` runs
/// it uncached and reports no close.
pub(crate) const ADVANCE_IN_PLACE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes
                    SET snapshot_start = ?1, kind = ?2, name = ?3, file_path = ?4,
                        locator_json = ?5, content = ?6,
                        enrichment_json = COALESCE(?12, enrichment_json),
                        review_due = COALESCE(json_extract(?12, '$.review_due'), review_due)
                 WHERE scope_kind = ?7 AND artifact_id = ?8 AND branch = ?9 AND node_id = ?10
                   AND snapshot_start = ?11 AND ",
    w::open!()
));

/// Re-stamps the start of every open working row of one band to the next
/// committed point. `promote`'s `promote_working` runs it uncached through
/// `returned_node_ids` and counts the returned ids.
pub(crate) const PROMOTE_OPEN_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_start = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND snapshot_start > ?5 AND snapshot_start < ?6
                   AND ",
    w::open!(),
    "
                 RETURNING node_id"
));

/// Re-stamps a working close of a pre-session committed row forward to the
/// next committed point. `promote`'s `promote_working` runs it uncached
/// through `returned_node_ids` and counts the returned ids.
pub(crate) const PROMOTE_PRE_SESSION_CLOSE_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET snapshot_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (snapshot_start % ?6 = 0 OR snapshot_start < ?6)
                   AND snapshot_end > ?5 AND snapshot_end < ?1 AND ",
    w::not_open_end!(),
    "
                 RETURNING node_id"
));

/// Deletes the closed working rows of one band. `promote`'s `promote_working`
/// runs it uncached through `returned_node_ids` and counts the returned ids.
pub(crate) const DELETE_WORKING_RESIDUE_SQL: PerLayout = per_layout!(|w| concat!(
    "DELETE FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND snapshot_start > ?4 AND snapshot_start < ?5
                   AND ",
    w::closed!(),
    // The unary `+` keeps the guard off the closed rows' index, so the
    // delete seeks the band's starts, never every closed row of the scope.
    " AND +",
    w::not_open_end!(),
    "
                 RETURNING node_id"
));

/// Re-opens first-edit-closed committed originals to HEAD, guarded by `NOT
/// EXISTS` of the conflict predicate so a candidate with conflicting later
/// committed truth is LEFT CLOSED (reported as an anomaly, never silently
/// resurrected — the executed P8 fix). The UPDATE target is UNALIASED (SQLite
/// does not reliably support aliasing an UPDATE target); the correlated `later`
/// subquery references the outer row by the bare table name `nodes`, matching
/// the `c`-aliased predicate of `reconcile`'s `REOPEN_ANOMALY_SQL` arm-for-arm.
pub(crate) const REOPEN_GUARDED_SQL: PerLayout = per_layout!(|w| {
    concat!(
    "UPDATE nodes SET snapshot_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (snapshot_start % ?4 = 0 OR snapshot_start < ?4)
       AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end >= ?4 AND snapshot_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM nodes AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.node_id = nodes.node_id
              AND (
                  (",
    w::open!("later."),
    " AND (later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4))
                  OR ((later.snapshot_start % ?4 = 0 OR later.snapshot_start < ?4) AND later.snapshot_start > nodes.snapshot_start)
                  OR (",
    w::closed!("later."),
    " AND (later.snapshot_end % ?4 = 0 OR later.snapshot_end < ?4) AND later.snapshot_end > nodes.snapshot_start)
              )
       )
     RETURNING 1"
)
});

/// Deletes every GDD working node row of one scope, open or closed. Params
/// `(scope_kind, artifact_id, branch, SCALE)`.
pub(crate) const DELETE_WORKING_NODES_SQL: &str = "DELETE FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND snapshot_start >= ?4 AND snapshot_start % ?4 != 0
     RETURNING 1";

/// Deletes every node row of one artifact scope that starts at `?3`.
/// `ingest_checkpoint`'s `invert_applied_candidate` runs it uncached to drop
/// the rows an unpublished candidate opened; the count is unused.
pub(crate) const DELETE_STARTED_AT_SQL: &str = "DELETE FROM nodes
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND snapshot_start = ?3";

/// Reopens every node row of one artifact scope whose window ends at `?3`.
/// `ingest_checkpoint`'s `invert_applied_candidate` runs it uncached to undo
/// the closes of an unpublished candidate; the count is unused.
pub(crate) const REOPEN_ENDED_AT_SQL: &str = "UPDATE nodes SET snapshot_end = NULL
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND snapshot_end = ?3";
