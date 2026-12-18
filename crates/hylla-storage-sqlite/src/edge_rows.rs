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

use crate::window::{Layout, PerLayout, in_layout, per_layout};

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

/// Only the edge's own scope shares its snapshot clock. A NULL row reference
/// means unresolved: a foreign or absent endpoint, or an edge stored before
/// the row-reference columns existed.
fn endpoint_row(column: &str) -> String {
    format!(
        "(SELECT CASE WHEN n.snapshot_end IS NULL OR n.snapshot_end > e.snapshot_start
                    OR (n.snapshot_end >= {scale} AND n.snapshot_end % {scale} <> 0
                        AND (e.snapshot_start % {scale} = 0 OR n.snapshot_end / {scale} <> e.snapshot_start / {scale}))
                   THEN n.uuid END
          FROM nodes n
          WHERE n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id AND n.branch = e.branch
            AND n.node_id = e.{column} AND n.snapshot_start <= e.snapshot_start
            AND (n.snapshot_start < {scale} OR n.snapshot_start % {scale} = 0
                 OR (e.snapshot_start % {scale} <> 0 AND n.snapshot_start / {scale} = e.snapshot_start / {scale}))
          ORDER BY n.snapshot_start DESC LIMIT 1)",
        scale = hylla_model::Snapshot::SCALE,
    )
}

/// Check the very row the edge insert would bind, not just the current row for its id.
pub(crate) fn live_membership_source_sql(layout: Layout) -> &'static str {
    use std::sync::LazyLock;
    fn sql(layout: Layout) -> String {
        format!(
            "WITH e(scope_kind, artifact_id, branch, from_id, snapshot_start) AS (VALUES (?1,?2,?3,?4,?5))
             SELECT EXISTS (SELECT 1 FROM e JOIN nodes live ON live.uuid = {} WHERE {})",
            endpoint_row("from_id"),
            in_layout!(layout, |w| w::open!("live.")),
        )
    }
    static SQL: [LazyLock<String>; 2] = [
        LazyLock::new(|| sql(Layout::NullOpen)),
        LazyLock::new(|| sql(Layout::MaxOpen)),
    ];
    SQL[layout.index()].as_str()
}

fn corpus_edge_insert(values: &str) -> String {
    format!(
        "WITH incoming({COLUMNS}) AS (VALUES {values})
             INSERT INTO edges ({COLUMNS}, from_row, to_row)
             SELECT e.*, {}, {} FROM incoming e WHERE true",
        endpoint_row("from_id"),
        endpoint_row("to_id")
    )
}

/// The old UUID must name unpublished residue, not retained committed history.
macro_rules! relink_promoted_endpoint {
    ($row:literal, $id:literal) => {
        per_layout!(|w| concat!(
            "UPDATE edges SET ",
            $row,
            " = live.uuid FROM nodes AS live
             WHERE edges.scope_kind = ?1 AND edges.artifact_id = ?2 AND edges.branch = ?3
               AND edges.snapshot_start > ?4 AND edges.snapshot_start < ?5
               AND ",
            w::open!("edges."),
            "
               AND live.scope_kind = ?1 AND live.artifact_id = ?2 AND live.branch = ?3
               AND live.node_id = edges.",
            $id,
            " AND live.snapshot_start = ?5
               AND ",
            w::open!("live."),
            " AND EXISTS (
                   SELECT 1 FROM nodes old WHERE old.uuid = edges.",
            $row,
            "
                   AND old.scope_kind = live.scope_kind AND old.artifact_id = live.artifact_id
                   AND old.branch = live.branch AND old.node_id = live.node_id
                   AND old.snapshot_start > ?4 AND old.snapshot_start < ?5
                   AND ",
            w::closed!("old."),
            " AND ",
            w::not_open_end!("old."),
            ")"
        ))
    };
}

pub(crate) const RELINK_PROMOTED_ENDPOINTS: [PerLayout; 2] = [
    relink_promoted_endpoint!("from_row", "from_id"),
    relink_promoted_endpoint!("to_row", "to_id"),
];

/// A connection-local plan, empty between writes. Both ends can change at
/// different snapshots in one batch, or at the same snapshot in one step.
pub(crate) const CREATE_COPY_PLAN: &str = "CREATE TEMP TABLE IF NOT EXISTS incident_copy_plan (
    edge INTEGER NOT NULL, start INTEGER NOT NULL, from_row TEXT, to_row TEXT,
    PRIMARY KEY(edge, start)) WITHOUT ROWID";

macro_rules! plan_copies {
    ($prior:literal) => {
        concat!("WITH replacements AS MATERIALIZED (
    SELECT old.uuid AS prior, new.uuid AS successor, new.snapshot_start AS start
    FROM json_each(?1) input CROSS JOIN nodes new CROSS JOIN nodes old
    WHERE new.scope_kind=?2 AND new.artifact_id=?3 AND new.branch=?4
      AND new.node_id=json_extract(input.value,'$[0]') AND new.snapshot_start=json_extract(input.value,'$[1]')
      AND old.scope_kind=new.scope_kind AND old.artifact_id=new.artifact_id AND old.branch=new.branch
      AND old.node_id=new.node_id AND ", $prior, "
), incident AS (
    SELECT e.rowid AS edge, r.start, r.successor AS f, NULL AS t FROM replacements r CROSS JOIN edges e
    WHERE e.from_row=r.prior AND e.snapshot_end IS NULL
    UNION ALL
    SELECT e.rowid, r.start, NULL, r.successor FROM replacements r CROSS JOIN edges e
    WHERE e.to_row=r.prior AND e.snapshot_end IS NULL
) INSERT INTO incident_copy_plan SELECT edge, start, max(f), max(t) FROM incident GROUP BY edge, start")
    };
}

pub(crate) const PLAN_COPIES: &str = plan_copies!("old.snapshot_end=new.snapshot_start");
pub(crate) const PLAN_WORKING_COPIES: &str =
    plan_copies!("old.snapshot_start=json_extract(input.value,'$[2]')");

/// An edge starting at or after the replacement has no history on the old
/// endpoint. Bind it in place without changing its start.
pub(crate) const REBIND_AT_START: &str = "UPDATE edges SET
    from_row=coalesce(p.f,edges.from_row), to_row=coalesce(p.t,edges.to_row)
    FROM (SELECT p.edge, max(p.from_row) AS f, max(p.to_row) AS t FROM incident_copy_plan p
          JOIN edges e ON e.rowid=p.edge WHERE e.snapshot_start>=p.start GROUP BY p.edge) p
    WHERE edges.rowid=p.edge";

pub(crate) const REMOVE_REBOUND: &str = "DELETE FROM incident_copy_plan AS p WHERE EXISTS
    (SELECT 1 FROM edges e WHERE e.rowid=p.edge AND e.snapshot_start>=p.start)";

pub(crate) const INSERT_COPIES: &str = "WITH generations AS (
    SELECT edge, start, lead(start) OVER chain AS end,
           max(from_row) OVER chain AS f, max(to_row) OVER chain AS t
    FROM incident_copy_plan WINDOW chain AS (PARTITION BY edge ORDER BY start)
) INSERT INTO edges(scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind,
    algo_provenance, confidence, confidence_tier, veracity, snapshot_start, snapshot_end,
    span_ordinal, span_start, span_end, from_row, to_row)
    SELECT e.scope_kind,e.artifact_id,e.branch,e.from_id,e.to_id,e.edge_family,e.relation_kind,
           e.algo_provenance,e.confidence,e.confidence_tier,e.veracity,g.start,g.end,
           e.span_ordinal,e.span_start,e.span_end,coalesce(g.f,e.from_row),coalesce(g.t,e.to_row)
    FROM generations g JOIN edges e ON e.rowid=g.edge";

pub(crate) const CLOSE_COPY_SOURCES: &str = "UPDATE edges SET snapshot_end=p.start
    FROM (SELECT edge,min(start) AS start FROM incident_copy_plan GROUP BY edge) p
    WHERE edges.rowid=p.edge";

/// Count each remaining incident edge once, even if both endpoints will be deleted.
pub(crate) const COUNT_RESIDUE_INCIDENT_EDGES: PerLayout = per_layout!(|w| concat!(
    "SELECT COUNT(DISTINCT e.uuid) FROM nodes n JOIN edges e
        ON e.from_row = n.uuid OR e.to_row = n.uuid
      WHERE n.scope_kind = ?1 AND n.artifact_id = ?2 AND n.branch = ?3
        AND n.snapshot_start > ?4 AND n.snapshot_start < ?5 AND ",
    w::closed!("n."),
    " AND +",
    w::not_open_end!("n.")
));

/// Plain working-edge insert: duplicate opens must fail rather than upsert.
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

/// Batch upsert for the requested row count; only corpus edges carry row references.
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

/// Reuse statement text for the two recurring batch sizes: one row or a full chunk.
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

/// Closes every open edge row of artifact `?2` on branch `?3` at `?1`.
/// `artifact`'s `delete_artifact` runs it uncached; the count is unused.
pub(crate) const CLOSE_OPEN_OF_ARTIFACT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE edges SET snapshot_end = ?1
             WHERE scope_kind = 'artifact' AND artifact_id = ?2 AND branch = ?3 AND ",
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
