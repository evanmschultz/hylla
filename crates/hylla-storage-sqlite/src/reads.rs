//! Cursor-drained + paged reads for the embedded SQLite adapter — the read
//! side matching [`hylla_storage::Storage`]'s `get_node`/`nodes`/
//! `nodes_page`/`edges`/`edges_page` shapes (see this crate's module doc for
//! why these stay inherent methods until every trait method exists).
//!
//! Two rules drive every query built here:
//!
//! - **Cursor-drained by default, explicit-limit truncation only**
//!   (NO SILENT CAPS): [`SqliteStorage::nodes`]/[`SqliteStorage::edges`]
//!   stream every matching row with no page-size cap of their own — a
//!   caller draining the stream to completion sees everything. Only
//!   `nodes_page`/`edges_page` ever return fewer than all matching rows, and
//!   they always say so via [`hylla_model::Page::truncated`].
//! - **Real time-travel**: `snapshot = None` reads HEAD (`snapshot_end IS
//!   NULL`); `Some(SnapshotPredicate::At(v))` selects whichever row's window
//!   actually contains `v` — including a closed history row `apply()` left
//!   behind when it closed a prior window (see `crate::apply`'s module doc) —
//!   and the four inequality comparators select COMMITTED history by
//!   `snapshot_start`. Working-band GDD rows (the in-flight edit overlay) are
//!   excluded from every COMMITTED read: the four inequalities (F2) AND an
//!   `At(committed)` point-in-time read (the RETRO ghost).
//!   Only HEAD and a working-pinned `At(working)` read keep the overlay; see
//!   [`crate::window::push_snapshot_predicate`].

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::stream::{BoxStream, try_unfold};
use hylla_model::{
    ArtifactRef, Axis, ConfidenceTier, ContainsSpan, Cursor, Edge, EdgeFamily, EdgeQuery,
    Enrichment, GitPredicate, Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Page,
    Scope, Snapshot, SnapshotPredicate, SnapshotWindow, Validate, VersionPredicate,
};
use rusqlite::types::Value;
use rusqlite::{Connection, Row};

use hylla_storage::{
    BoardFormat, EdgeLabelCount, GraphEdgeRow, GraphHead, GraphNodeRow, NodeKindCount,
    NodeLabelRow, WorkReceiptRow, WorkingBandState,
};

use crate::conn::{Conn, ReadSteps};
use crate::cursor::{ResumeKey, ResumeKind};
use crate::page::build_page;
use crate::schema::{WORK_CARD_PLACE, WORK_LIVE_END, WORK_QUESTION_IS_REQUEST};
use crate::window::{
    Layout, NODE_IDENTITY, PerLayout, end_from_stored, open_end, per_layout, push_edge_visibility,
    push_snapshot_predicate, without_start_seek,
};
use crate::{SqliteError, SqliteStorage, StoreRole, scope_columns};

#[derive(Clone, Copy, PartialEq, Eq)]
struct EdgeRead {
    layout: Layout,
    role: StoreRole,
}

/// One generation on one physical, query-only connection. Oldest scopes leave first.
#[derive(Default)]
pub(crate) struct ScopedHeads {
    version: Option<i64>,
    entries: std::collections::VecDeque<(Scope, EdgeRead, GraphHead)>,
}

impl ScopedHeads {
    fn get_or_read(
        &mut self,
        version: i64,
        scope: &Scope,
        read: EdgeRead,
        count: impl FnOnce() -> Result<GraphHead, SqliteError>,
    ) -> Result<GraphHead, SqliteError> {
        const MAX_ENTRIES: usize = 32;
        if self.version != Some(version) {
            self.entries.clear();
            self.version = Some(version);
        }
        if let Some((_, _, head)) = self
            .entries
            .iter()
            .find(|(s, r, _)| s == scope && *r == read)
        {
            return Ok(*head);
        }
        let head = count()?;
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back((scope.clone(), read, head));
        Ok(head)
    }
}

impl EdgeRead {
    fn work(layout: Layout) -> Self {
        Self {
            layout,
            role: StoreRole::Work,
        }
    }
}

impl From<&SqliteStorage> for EdgeRead {
    fn from(store: &SqliteStorage) -> Self {
        Self {
            layout: store.layout(),
            role: store.role(),
        }
    }
}

#[cfg(test)]
impl From<Layout> for EdgeRead {
    fn from(layout: Layout) -> Self {
        Self {
            layout,
            role: StoreRole::Corpus,
        }
    }
}

/// `kind`, `name` and `content` are cast to BLOB because each is raw text that
/// may legally contain U+0000 — a tier-2 node's `name` is its whole source
/// expression — and a BLOB is read by length. See
/// [`crate::text::blob_text`], the only thing permitted to read those positions.
pub(crate) const NODE_COLUMNS: &str = "scope_kind, artifact_id, branch, node_id, \
     CAST(kind AS BLOB) AS kind, CAST(name AS BLOB) AS name, \
     locator_json, snapshot_start, snapshot_end, enrichment_json, \
     CAST(content AS BLOB) AS content, veracity, embedding_rejected, external_calls_json, \
     split_label_json, structural_only";

/// How many columns [`NODE_COLUMNS`] selects: where a statement that reads
/// more after them finds its next column.
pub(crate) const NODE_COLUMNS_WIDTH: usize = 16;

/// The pinned pair read [`SqliteStorage::get_node_pairs`] runs, named so a
/// test can pin its text.
pub(crate) fn node_pairs_sql(layout: Layout) -> String {
    format!(
        concat!(
            "SELECT {NODE_COLUMNS}, requested.key FROM json_each(?1) AS requested \
         CROSS JOIN nodes WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 \
         AND node_id = json_extract(requested.value, '$[0]') \
         AND snapshot_start <= json_extract(requested.value, '$[1]') \
         AND CASE WHEN json_extract(requested.value, '$[1]') % ?5 = 0 THEN \
           (snapshot_start < ?5 OR snapshot_start % ?5 = 0) AND \
           (",
            "{open}",
            " OR (snapshot_end > json_extract(requested.value, '$[1]') AND snapshot_end % ?5 = 0) \
            OR (snapshot_end >= ?5 AND snapshot_end % ?5 <> 0 AND NOT EXISTS \
              (SELECT 1 FROM nodes AS succ WHERE succ.scope_kind = nodes.scope_kind \
               AND succ.artifact_id = nodes.artifact_id AND succ.branch = nodes.branch \
               AND succ.node_id = nodes.node_id AND succ.snapshot_start % ?5 = 0 \
               AND succ.snapshot_start > nodes.snapshot_start \
               AND succ.snapshot_start <= json_extract(requested.value, '$[1]')))) \
         ELSE ",
            "{open}",
            " OR snapshot_end > json_extract(requested.value, '$[1]') END"
        ),
        NODE_COLUMNS = NODE_COLUMNS,
        open = crate::window::open(layout, ""),
    )
}

/// The stored form of a node's external calls: NULL for none, so a node
/// without any reads the same as every row written before the column.
///
/// # Errors
/// [`SqliteError`] when the calls cannot serialize.
pub(crate) fn external_calls_json(
    calls: &[hylla_model::ExternalCall],
) -> Result<Option<String>, SqliteError> {
    if calls.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(calls)?))
}

const COMPACT_CARD_CONTENT: &str = "CASE WHEN NOT json_valid(nodes.content) THEN nodes.content WHEN EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation) THEN (SELECT validation_content FROM work_addressed_versions route WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.snapshot_start=nodes.snapshot_start) ELSE nodes.content END";

/// The stored form of a split label (a node's or an artifact's): NULL for
/// none, which is what every row written before the column recorded.
///
/// # Errors
/// [`SqliteError`] when the label cannot serialize.
pub(crate) fn split_label_json(
    label: Option<&hylla_model::SplitLabel>,
) -> Result<Option<String>, SqliteError> {
    label
        .map(serde_json::to_string)
        .transpose()
        .map_err(Into::into)
}

/// The label a `split_label_json` column holds.
///
/// # Errors
/// [`SqliteError`] when the stored JSON is not a label.
pub(crate) fn split_label_from(
    json: Option<String>,
) -> Result<Option<hylla_model::SplitLabel>, SqliteError> {
    json.map(|json| serde_json::from_str(&json))
        .transpose()
        .map_err(Into::into)
}

/// The flag a `structural_only` column holds. Anything but 0 or 1 is a row no
/// writer made, so it fails loud rather than reading as either answer.
///
/// # Errors
/// [`SqliteError::CorruptRow`] for any other stored value.
pub(crate) fn structural_only_from(stored: i64) -> Result<bool, SqliteError> {
    match stored {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(SqliteError::CorruptRow(format!(
            "stored structural_only is {other}, not 0 or 1"
        ))),
    }
}

/// The id-only projection `node_ids` reads — named so the guard test can
/// assert the select list rather than pattern-match a literal.
const NODE_ID_COLUMN: &str = "node_id";

pub(crate) fn count_payload(counter: &AtomicU64) {
    let _ = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        Some(value.saturating_add(1))
    });
}

const EDGE_COLUMNS: &str = "scope_kind, artifact_id, branch, from_id, to_id, edge_family, \
     relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start, snapshot_end, \
     veracity, span_ordinal, span_start, span_end";

/// The columns [`SqliteStorage::graph_nodes`] reads, in [`row_to_graph_node`]'s
/// order: the identity, the kind and name (cast to BLOB for the reason
/// [`NODE_COLUMNS`] gives), and whether an enrichment is stored. No row body,
/// locator or JSON column is selected, so none is read or decoded.
const GRAPH_NODE_COLUMNS: &str = "node_id, CAST(kind AS BLOB) AS kind, \
     CAST(name AS BLOB) AS name, enrichment_json IS NOT NULL";

/// The columns [`SqliteStorage::node_labels_by_ids`] reads, in
/// [`row_to_node_label`]'s order: the identity, the kind and name (cast to BLOB
/// for the reason [`NODE_COLUMNS`] gives) and the veracity. No row body, locator
/// or JSON column is selected, so none is read or decoded.
const NODE_LABEL_COLUMNS: &str = "node_id, CAST(kind AS BLOB) AS kind, \
     CAST(name AS BLOB) AS name, veracity";

/// The columns [`SqliteStorage::graph_edges`] reads, in [`row_to_graph_edge`]'s
/// order: the two ends, the family and the verb, none of the provenance.
const GRAPH_EDGE_COLUMNS: &str = "from_id, to_id, edge_family, relation_kind";

/// The one-node HEAD read [`SqliteStorage::get_node`] runs, named so a test
/// can measure the statement the read itself runs.
pub(crate) fn get_node_sql(layout: Layout) -> String {
    format!(
        "SELECT {NODE_COLUMNS} FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND node_id = ?4 AND {open}",
        open = crate::window::open(layout, "")
    )
}

/// The working rows of one artifact scope, as
/// [`SqliteStorage::working_band_state_on`] counts them: how many rows carry a
/// working stamp on either end, and the greatest working value of either end,
/// over `nodes` and `edges`. `?1` is `SCALE`; `?2` to `?4` name the scope.
pub(crate) const WORKING_BAND_STATE_SQL: PerLayout = per_layout!(|w| {
    concat!(
    "SELECT
                     (SELECT COUNT(*) FROM nodes
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((snapshot_start >= ?1 AND snapshot_start % ?1 != 0)
                              OR (",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
                                   AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0)))
                     AS node_rows,
                     (SELECT COUNT(*) FROM edges
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((snapshot_start >= ?1 AND snapshot_start % ?1 != 0)
                              OR (",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
                                   AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0))) AS edge_rows,
                     (SELECT MAX(v) FROM (
                          SELECT snapshot_start AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                          UNION ALL
                          SELECT snapshot_end AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
                             AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                          UNION ALL
                          SELECT snapshot_start AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND snapshot_start >= ?1 AND snapshot_start % ?1 != 0
                          UNION ALL
                          SELECT snapshot_end AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    "
                             AND snapshot_end >= ?1 AND snapshot_end % ?1 != 0
                     )) AS max_working"
)
});

impl SqliteStorage {
    /// A change token comparable only across samples on this handle or its clones.
    ///
    /// The persistent query-only reader sees commits from this handle's writer
    /// and from other connections. Memory and unsplit stores return `None`;
    /// callers must keep their ordinary read path in that case.
    ///
    /// # Errors
    /// SQLite or declared contention failure while sampling the reader.
    pub async fn data_version(&self) -> Result<Option<i64>, SqliteError> {
        self.conn.data_version().await
    }

    /// Reads one node by `id` within `scope`, at HEAD (the currently-open
    /// window) — mirrors [`hylla_storage::Storage::get_node`], which takes
    /// no snapshot predicate (time-travel reads go through `nodes`/
    /// `nodes_page`'s `NodeQuery::snapshot` instead).
    ///
    /// # Errors
    /// [`SqliteError::NodeNotFound`] if no open row matches — never a
    /// default-constructed `Node` (identity-triple round-trip contract).
    pub async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, SqliteError> {
        let layout = self.layout();
        let sql = get_node_sql(layout);
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        let (scope, id) = (scope.clone(), id.clone());
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
                match rows.next()? {
                    Some(row) => {
                        count_payload(&payload_rows);
                        row_to_node(row)
                    }
                    None => Err(SqliteError::NodeNotFound {
                        scope: scope.clone(),
                        id: id.clone(),
                    }),
                }
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::max_working_seq_in_band`]: the highest
    /// WORKING sub-sequence any row of `id` (OPEN or CLOSED) occupies within
    /// committed `band`, or `None` when no row touches it.
    ///
    /// Scans EVERY row of the identity (no `snapshot_end IS NULL` filter — the
    /// whole point is to see closed history the whole-file legs must mint
    /// above, V2b-F1) and folds the max working seq over both endpoints. `band`
    /// membership + the `value % SCALE` seq extraction go through the domain
    /// [`Snapshot`] comparators rather than embedding `SCALE` in SQL, so the
    /// scaled-encoding contract stays single-sourced in `hylla-model`. A
    /// committed endpoint (seq `0`) contributes `0`, so an identity that exists
    /// only committed in `band` yields `Some(0)` (recreate lands at seq `1`),
    /// while an absent identity yields `None`.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, SqliteError> {
        let (scope, id) = (scope.clone(), id.clone());
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                let mut stmt = conn.prepare(
                    "SELECT snapshot_start, snapshot_end FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4",
                )?;
                let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;

                let mut max: Option<i64> = None;
                while let Some(row) = rows.next()? {
                    let start: i64 = row.get(0)?;
                    let end: Option<i64> = row.get(1)?;
                    for v in [Some(start), end_from_stored(end)].into_iter().flatten() {
                        if Snapshot::new(v).band() == band {
                            let seq = Snapshot::new(v).seq();
                            max = Some(max.map_or(seq, |m| m.max(seq)));
                        }
                    }
                }
                Ok(max)
            })
            .await
    }

    pub(crate) async fn has_open_working_edge(
        &self,
        scope: &Scope,
        band: i64,
        baseline: Option<Snapshot>,
    ) -> Result<bool, SqliteError> {
        if band == 0 {
            return Ok(false); // Raw band-zero stamps are not GDD edits.
        }
        let lower = Snapshot::committed(band)?.value();
        let upper = lower.saturating_add(Snapshot::SCALE); // i64::MAX is the reserved open end.
        let layout = self.layout();
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                let mut params = vec![
                    Value::Text(kind.into()),
                    Value::Text(artifact.into()),
                    Value::Text(branch.into()),
                    Value::Integer(lower),
                    Value::Integer(upper),
                ];
                let mut sql = format!(
                    "SELECT EXISTS(SELECT 1 FROM edges w WHERE w.scope_kind = ? AND w.artifact_id = ?
                       AND w.branch = ? AND w.snapshot_start > ? AND w.snapshot_start < ? AND {}",
                    crate::window::open(layout, "w.")
                );
                if let Some(at) = baseline {
                    // Compare the raw logical link, not its window or the endpoint UUIDs
                    // that change when an incident link follows a replacement node row.
                    let id = crate::window::EDGE_IDENTITY;
                    let mut same = id
                        .identity_cols
                        .iter()
                        .map(|col| format!("edges.{col} = w.{col}"))
                        .collect::<Vec<_>>();
                    for col in [
                        "algo_provenance", "confidence", "confidence_tier", "veracity",
                        "span_ordinal", "span_start", "span_end",
                    ] {
                        same.push(format!("edges.{col} IS w.{col}"));
                    }
                    push_snapshot_predicate(
                        layout,
                        &mut same,
                        &mut params,
                        Some(SnapshotPredicate::at(at)),
                        id,
                    );
                    sql.push_str(" AND NOT EXISTS(SELECT 1 FROM edges WHERE ");
                    sql.push_str(&same.join(" AND "));
                    sql.push(')');
                }
                sql.push(')');
                Ok(conn.query_row(&sql, rusqlite::params_from_iter(params), |row| row.get(0))?)
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::working_band_state`]: the cheap aggregate
    /// read the MCP first-write gate consults to tell a crashed session's STRANDED
    /// working band from a fresh one (crash-recovery SESSION half). `None` when no
    /// working row exists for `(artifact, branch)`.
    ///
    /// A working row is one OFF a committed `SCALE` boundary (`% SCALE != 0`) AND
    /// at/above band 1 (`>= SCALE`) — the SAME [`is_gdd_working_band`] predicate
    /// [`SqliteStorage::reconcile_working_band`] deletes on, so legacy raw
    /// sub-`SCALE` committed content (`Snapshot::new(1..)`) is never mistaken for
    /// GDD residue. `max_working` folds the MAX over BOTH endpoints of BOTH tables
    /// (a mid-session delete CLOSES a row at a working `snapshot_end`, consuming that
    /// seq even though no row starts there — a resume must mint strictly above it),
    /// and `row_count` counts every row, nodes + edges, carrying a working stamp
    /// on EITHER endpoint (open edits, closed residue, and delete-only closes). `band`/`max_seq` derive from the packed `max_working`
    /// through the domain [`Snapshot`] accessors, keeping the scaled-encoding
    /// contract single-sourced in `hylla-model`.
    ///
    /// [`is_gdd_working_band`]: crate::apply::is_gdd_working_band
    ///
    /// # Errors
    /// [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an empty-field
    /// `r` — the phantom-key reject the sibling band methods share — or
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, SqliteError> {
        r.validate().map_err(|e| {
            SqliteError::Validation(hylla_model::ChangeSetError::Node(
                hylla_model::NodeError::InvalidScope(e),
            ))
        })?;
        let r = r.clone();
        let layout = self.layout();
        self.conn
            .with_read(move |conn| Self::working_band_state_on(conn, layout, &r))
            .await
    }

    /// The aggregate behind [`Self::working_band_state`], taking any
    /// connection so a write transaction (which derefs to one) runs the SAME
    /// predicate under its own lock. One definition of "a working row" serves
    /// the MCP first-write gate, the ingest pre-check and the candidate-apply
    /// refusal: two copies of this SQL could drift, and ingest would then
    /// refuse a band the gate calls fresh, or apply past one the pre-check
    /// refused.
    ///
    /// The caller has validated `r`.
    pub(crate) fn working_band_state_on(
        conn: &Connection,
        layout: Layout,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, SqliteError> {
        let scale = Snapshot::SCALE;
        let scope = Scope::Artifact(r.clone());
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);

        // ONE aggregate: `row_count` = stranded working rows (nodes + edges), and
        // `max_working` = greatest working packed value across BOTH endpoints of
        // BOTH tables. A NULL `max_working` (empty band) pairs with a `0` count →
        // `None`. `?1` (SCALE) is reused across every arm (SQLite numbered params).
        //
        // `row_count` counts a row that carries a working stamp on EITHER endpoint:
        // a working `snapshot_start` (an open working edit) OR a working
        // `snapshot_end` (a mid-session delete/edge-remove CLOSE, whose
        // `snapshot_start` stays COMMITTED — `% SCALE = 0` — and has NO successor
        // row). Counting only working starts would classify a delete-only /
        // edge-remove-only crashed session as FRESH (`row_count = 0` while
        // `max_working` is populated), silently continuing a dead session's band.
        // The `OR` dedupes per row (a row opened AND closed in-session counts once).
        let mut stmt = conn.prepare(WORKING_BAND_STATE_SQL.get(layout))?;
        let mut rows = stmt.query((scale, scope_kind, artifact_id, branch))?;

        // The aggregate always yields exactly one row; a missing row is a
        // driver-level failure, surfaced loud rather than defaulted to `None`.
        let row = rows.next()?.ok_or_else(|| {
            SqliteError::CorruptRow("working_band_state aggregate returned no row".into())
        })?;
        let node_rows = row_count(row.get(0)?)?;
        let edge_row_count = row_count(row.get(1)?)?;
        let row_count = node_rows + edge_row_count;
        let max_working: Option<i64> = row.get(2)?;
        match (row_count, max_working) {
            // Empty band: no stranded working rows → a genuinely fresh band.
            (0, _) => Ok(None),
            // `row_count` counts rows carrying a working stamp on either endpoint,
            // and `max_working` unions those SAME stamps — so `n > 0` with a NULL
            // `max_working` is impossible under a coherent band. Fail LOUD rather
            // than coerce a stranded band to fresh.
            (_, None) => Err(SqliteError::CorruptRow(
                "working_band_state: stranded row_count > 0 but no working stamp".into(),
            )),
            (row_count, Some(v)) => {
                let s = Snapshot::new(v);
                Ok(Some(WorkingBandState {
                    band: s.band(),
                    max_seq: s.seq(),
                    row_count,
                    edge_row_count,
                }))
            }
        }
    }

    /// Backs [`hylla_storage::Storage::graph_head`]. Counts follow HEAD visibility.
    /// The marker uses all stored-open starts, even on a corpus edge hidden by a
    /// closed endpoint. An empty scope returns all zeros.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, SqliteError> {
        // One operation over both aggregates: a write committing between them
        // would pair one table's pre-write count with the other's post-write
        // count.
        let read = EdgeRead::from(self);
        let steps = self.conn.read_steps();
        let heads = self.conn.scoped_heads();
        self.conn
            .with_read(move |conn| {
                let count = || {
                    if read.role == StoreRole::Corpus {
                        return crate::head_counts::read(conn, read.layout, scope.as_ref(), &steps);
                    }
                    let (node_count, node_max) =
                        head_count_max(conn, read, "nodes", scope.as_ref(), Some(&steps))?;
                    let (edge_count, edge_max) =
                        head_count_max(conn, read, "edges", scope.as_ref(), Some(&steps))?;
                    Ok(GraphHead {
                        node_count,
                        edge_count,
                        max_snapshot: node_max.max(edge_max),
                    })
                };
                let (Some(heads), Some(scope)) = (&heads, &scope) else {
                    return count();
                };
                // The token must not be newer than the counts it protects.
                let version = conn.query_row("PRAGMA main.data_version", [], |row| row.get(0))?;
                heads
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get_or_read(version, scope, read, count)
            })
            .await
    }

    /// The same stored-open maximum as `graph_head`, without the counts.
    pub(crate) async fn latest_open_snapshot(&self, scope: &Scope) -> Result<i64, SqliteError> {
        self.refuse_on_lean("the latest open snapshot")?;
        let (kind, artifact, branch) = scope_columns(scope);
        let params = [kind.to_string(), artifact.to_string(), branch.to_string()];
        let open = crate::window::open(self.layout(), "");
        let sql = format!(
            "SELECT max(
                coalesce((SELECT snapshot_start FROM nodes INDEXED BY idx_nodes_opened
                    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND {open}
                    ORDER BY snapshot_start DESC LIMIT 1), 0),
                coalesce((SELECT snapshot_start FROM edges INDEXED BY idx_edges_opened
                    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND {open}
                    ORDER BY snapshot_start DESC LIMIT 1), 0))"
        );
        self.conn
            .with_read(move |conn| {
                Ok(
                    conn.query_row(&sql, rusqlite::params_from_iter(params.iter()), |row| {
                        row.get(0)
                    })?,
                )
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::node_counts`]: one `GROUP BY kind` over
    /// the rows [`SqliteStorage::nodes`] selects for `q`, built from the same
    /// [`node_predicates`], so the counts and the rows cannot drift. It reads
    /// the kind and whether an enrichment is stored, never a row body, so it
    /// counts no payload row.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure;
    /// [`SqliteError::CorruptRow`] for a NULL kind.
    pub async fn node_counts(&self, q: NodeQuery) -> Result<Vec<NodeKindCount>, SqliteError> {
        let layout = self.layout();
        let (clauses, params) = node_predicates(layout, &q);
        let sql = format!(
            "SELECT CAST(kind AS BLOB), COUNT(*), COUNT(enrichment_json) FROM nodes {} \
             GROUP BY kind",
            where_clause(&clauses)
        );
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut counts = Vec::new();
                while let Some(row) = rows.next()? {
                    let kind = crate::text::blob_text(row, 0, "kind")?
                        .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
                    counts.push(NodeKindCount {
                        kind,
                        nodes: row_count(row.get(1)?)?,
                        enriched: row_count(row.get(2)?)?,
                    });
                }
                Ok(counts)
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::edge_counts`]: one `GROUP BY` over the
    /// rows [`SqliteStorage::edges`] selects for `q`, built from the same
    /// [`edge_predicates`]. Each group's label is the one [`Edge::label`]
    /// gives, so two groups naming one label and tier merge into one entry.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure;
    /// [`SqliteError::CorruptRow`] for a stored family or tier no writer makes.
    pub async fn edge_counts(&self, q: EdgeQuery) -> Result<Vec<EdgeLabelCount>, SqliteError> {
        let (sql, params) = edge_count_sql(self, &q);
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut counts: Vec<EdgeLabelCount> = Vec::new();
                while let Some(row) = rows.next()? {
                    let family: String = row.get(0)?;
                    let relation_kind: String = row.get(1)?;
                    let tier: String = row.get(2)?;
                    let edges = row_count(row.get(3)?)?;
                    let family = EdgeFamily::from_token(&family).ok_or_else(|| {
                        SqliteError::CorruptRow(format!("unknown stored edge_family: {family:?}"))
                    })?;
                    // The empty string stands for no verb, as in `row_to_edge`.
                    let label = if relation_kind.is_empty() {
                        family.as_str().to_owned()
                    } else {
                        relation_kind
                    };
                    let confidence_tier = confidence_tier_from_str(&tier)?;
                    match counts.iter_mut().find(|count| {
                        count.label == label && count.confidence_tier == confidence_tier
                    }) {
                        Some(count) => count.edges += edges,
                        None => counts.push(EdgeLabelCount {
                            label,
                            confidence_tier,
                            edges,
                        }),
                    }
                }
                Ok(counts)
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::high_water`]: one aggregate per table
    /// over every row in `scope`, closed ones included, since a close with no
    /// successor is exactly the snapshot an open-window marker cannot see.
    ///
    /// # Errors
    /// [`SqliteError::NotBuiltForLean`] on a Lean file;
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn high_water(&self, scope: &Scope) -> Result<Snapshot, SqliteError> {
        let scope = scope.clone();
        let counter = Arc::clone(&self.reader_high_water_queries);
        let format = self.high_water_format()?;
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                scope_high_water(
                    conn,
                    scope_kind,
                    artifact_id,
                    branch,
                    format,
                    Some(&counter),
                )
            })
            .await
    }

    /// The format the high-water mark is read for. A store whose format no
    /// schema open read yet reads the Legacy mark, which leaves out receipt
    /// numbers. Every board opener reads the format first, and the board graph
    /// refuses a store that reports none.
    ///
    /// # Errors
    /// [`SqliteError::NotBuiltForLean`] on a Lean file, whose mark is not
    /// built.
    pub(crate) fn high_water_format(&self) -> Result<BoardFormat, SqliteError> {
        self.refuse_on_lean("the high-water mark")?;
        Ok(self.board_format().unwrap_or(BoardFormat::Legacy))
    }

    /// Whether a board read may name the board read indexes: the work schema
    /// step made them, on either format. Without the names the planner walks
    /// every thread row of the scope.
    pub(crate) fn work_board_read_indexes(&self) -> bool {
        self.work_board_read_indexes
            .load(std::sync::atomic::Ordering::Acquire)
    }
}

/// A `COUNT` column as the `u64` the count types carry. SQLite never counts
/// below zero, so a negative value is a fault, never a count.
pub(crate) fn row_count(stored: i64) -> Result<u64, SqliteError> {
    u64::try_from(stored).map_err(|_| SqliteError::CorruptRow(format!("a row count read {stored}")))
}

/// Counts visible rows and reads the raw open maximum for `nodes` or `edges`.
fn head_count_max(
    conn: &Connection,
    read: EdgeRead,
    table: &str,
    scope: Option<&Scope>,
    steps: Option<&ReadSteps>,
) -> Result<(u64, i64), SqliteError> {
    let open = crate::window::open(read.layout, "");
    let params = scope.map(scope_columns);
    let scoped = |alias: &str| {
        if params.is_some() {
            format!(
                " AND {alias}scope_kind = ?1 AND {alias}artifact_id = ?2 AND {alias}branch = ?3"
            )
        } else {
            String::new()
        }
    };
    let discount = if table == "edges" && read.role == StoreRole::Corpus {
        // Writers bind UUIDs only within the edge's scope. Start at closed nodes
        // so a mostly live graph needs no two endpoint probes per open edge.
        let closed = crate::window::in_layout!(read.layout, |w| w::closed!("n."));
        let edge_open = crate::window::open(read.layout, "e.");
        let node_scope = scoped("n.");
        let incident = |column: &str| {
            format!(
                "SELECT e.rowid FROM nodes n INDEXED BY idx_nodes_closed
                 CROSS JOIN edges e INDEXED BY idx_edges_{column}
                 WHERE {closed}{node_scope} AND e.{column} = n.uuid AND {edge_open}"
            )
        };
        // UNION counts the edge once even if both ends refer to closed rows.
        format!(
            " - (SELECT COUNT(*) FROM ({} UNION {}))",
            incident("from_row"),
            incident("to_row")
        )
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT COUNT(*){discount}, COALESCE(MAX(snapshot_start), 0) FROM {table} WHERE {open}{}",
        scoped("")
    );
    #[cfg(test)]
    tests::capture_head_plan_sql(&sql);
    let params = params
        .into_iter()
        .flat_map(|(kind, id, branch)| [kind, id, branch]);
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    // A `COUNT`/`MAX` aggregate over any (even empty) table always yields
    // exactly one row — a missing row means a driver-level failure, surfaced
    // loud rather than defaulted to zero.
    let row = rows.next()?.ok_or_else(|| {
        SqliteError::CorruptRow(format!("aggregate over {table} returned no row"))
    })?;
    let count = row_count(row.get(0)?)?;
    let max: i64 = row.get(1)?;
    drop(rows);
    if let Some(steps) = steps {
        steps.add(&stmt);
    }
    Ok((count, max))
}

impl SqliteStorage {
    /// Streams unanswered settings request identities without their bodies.
    pub fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'static, Result<NodeId, SqliteError>> {
        let layout = self.layout();
        Box::pin(row_stream(
            self.conn.clone(),
            Self::work_pending_request_read(layout, scope, at, self.work_board_read_indexes()),
            row_to_node_id,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// The read walks settings requests alone, so it costs what they hold and no
    /// ordinary question, however many a board has answered. Both clauses are literal:
    /// a bound kind does not imply the partial index's predicate. Without the hint
    /// the planner walks every open row of the scope by `snapshot_start`.
    fn work_pending_request_read(
        layout: Layout,
        scope: Scope,
        at: Snapshot,
        indexed: bool,
    ) -> KeysetRead {
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
            NODE_ID_COLUMN,
        );
        if indexed {
            read.table = "nodes INDEXED BY idx_work_requests";
        }
        read.clauses.push("kind = 'work.question'".into());
        read.clauses.push(WORK_QUESTION_IS_REQUEST.into());
        let (mut clauses, params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope),
                kinds: vec!["answers".into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..EdgeQuery::default()
            },
        );
        clauses.push("to_id = nodes.node_id".into());
        read.clauses.push(format!(
            "NOT EXISTS (SELECT 1 FROM edges WHERE {})",
            clauses.join(" AND ")
        ));
        read.params.extend(params);
        read
    }

    /// Streams recipient matches without mapping unrelated payloads into Rust.
    pub fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'static, Result<NodeId, SqliteError>> {
        let layout = self.layout();
        let mut read = Self::work_addressed_read(layout, scope, at, recipients.clone());
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Box::pin(row_stream(
                self.conn.clone(),
                read,
                row_to_node_id,
                STREAM_CHUNK_ROWS,
            ));
        }
        let fallback = read.clauses.pop().expect("addressed predicate");
        let ready = "EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation)";
        read.clauses.push(format!("CASE WHEN NOT json_valid(nodes.content) THEN 1 WHEN {ready} THEN EXISTS(SELECT 1 FROM work_addressed_routes route JOIN json_each(?) recipient ON recipient.value=route.recipient WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.snapshot_start=nodes.snapshot_start) ELSE {fallback} END"));
        let recipients_json = serde_json::to_string(&recipients).expect("recipients");
        read.params
            .insert(read.params.len() - 2, Value::Text(recipients_json));
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node_id,
            STREAM_CHUNK_ROWS,
        ))
    }

    fn work_addressed_read(
        layout: Layout,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> KeysetRead {
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope),
                kinds: vec![
                    "work.card".into(),
                    "work.comment".into(),
                    "work.question".into(),
                    "work.answer".into(),
                ],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
            NODE_ID_COLUMN,
        );
        read.clauses.push(
            "(EXISTS (SELECT 1 FROM json_each(nodes.content, '$.to') addressed JOIN json_each(?) recipient ON addressed.value = recipient.value) OR (json_extract(nodes.content, '$.change.action') = 'recipients' AND EXISTS (SELECT 1 FROM json_each(nodes.content, '$.change.added') added JOIN json_each(?) recipient ON added.value = recipient.value)))".into(),
        );
        // Broken routing fields must reach decoding rather than disappear as unaddressed.
        let addressed = read.clauses.pop().expect("recipient predicate");
        read.clauses.push(format!("CASE WHEN json_valid(content) THEN ({addressed} OR json_type(content, '$.author') IS NOT 'text' OR (json_type(content, '$.to') IS NOT NULL AND json_type(content, '$.to') != 'array')) ELSE 1 END"));
        let recipients = serde_json::to_string(&recipients).expect("string recipients");
        read.params.push(Value::Text(recipients.clone()));
        read.params.push(Value::Text(recipients));
        read
    }

    /// Reads removal records without hydrating a card's discussion bodies.
    ///
    /// # Errors
    /// Invalid removal lists or storage failure.
    pub async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, SqliteError> {
        let layout = self.layout();
        let (sql, params) = Self::work_recipient_removals_query(layout, scope, card, at);
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut removals = Vec::new();
                while let Some(row) = rows.next()? {
                    if !row.get::<_, bool>(2)? {
                        let id: String = row.get(1)?;
                        return Err(SqliteError::WorkNodeCorrupt {
                            id: parse_node_id(&id)?,
                            reason: "content is not valid JSON".into(),
                        });
                    }
                    if let Some(json) = crate::text::blob_text(row, 0, "removed recipients")? {
                        let removed: Vec<String> = serde_json::from_str(&json)?;
                        if !removed.is_empty() {
                            removals.push(removed);
                        }
                    }
                }
                Ok(removals)
            })
            .await
    }

    fn work_recipient_removals_query(
        layout: Layout,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> (String, Vec<Value>) {
        let (nodes, mut params) = node_predicates(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
        );
        let (edges, edge_params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..EdgeQuery::default()
            },
        );
        params.extend(edge_params);
        params.push(Value::Text(card.to_string()));
        let sql = format!(
            "WITH n AS (SELECT rowid AS stored_row, node_id, kind, snapshot_start FROM nodes WHERE {}),
             e AS MATERIALIZED (SELECT from_id, to_id, relation_kind FROM edges WHERE {}),
             thread AS (
                 SELECT e.from_id AS id FROM e WHERE e.to_id = ? AND e.relation_kind = 'on'
                 UNION
                 SELECT answer.from_id FROM e answer JOIN e question ON answer.to_id = question.from_id
                 JOIN n ON n.node_id = question.from_id AND n.kind = 'work.question'
                 WHERE answer.relation_kind = 'answers' AND question.relation_kind = 'on' AND question.to_id = ?
             )
             SELECT CAST(CASE WHEN json_valid(payload.content) THEN json_extract(payload.content, '$.change.removed') END AS BLOB),
                 n.node_id, json_valid(payload.content)
             FROM thread JOIN n ON n.node_id = thread.id JOIN nodes payload ON payload.rowid = n.stored_row
             WHERE CASE WHEN json_valid(payload.content) THEN json_extract(payload.content, '$.change.action') = 'recipients' ELSE 1 END
             ORDER BY n.snapshot_start, n.node_id",
            nodes.join(" AND "), edges.join(" AND ")
        );
        params.push(Value::Text(card.to_string()));
        (sql, params)
    }

    /// Reads board ordering fields of the selected cards alone, each card's thread
    /// included, without mapping discussion payloads. A bad row is refused only when
    /// it is one of them.
    ///
    /// # Errors
    /// Invalid stored fields of a selected card, its dangling thread endpoints or
    /// storage failure.
    pub async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, SqliteError> {
        let layout = self.layout();
        use hylla_storage::WorkCardSelection;

        let metadata = self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        let indexed = self.work_board_read_indexes();
        let scope = scope.clone();
        let cards = cards.clone();
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut facts = Vec::new();
                let (driver, values): (CardFactsDriver, Vec<String>) = match &cards {
                    WorkCardSelection::Ids(ids) => (
                        CardFactsDriver::OneId,
                        ids.iter().map(ToString::to_string).collect(),
                    ),
                    WorkCardSelection::IdsStarting(start) => (
                        CardFactsDriver::OneId,
                        node_ids_starting(conn, &scope, start)?,
                    ),
                    WorkCardSelection::Columns(columns) => {
                        (CardFactsDriver::OneColumn, columns.clone())
                    }
                };
                if values.is_empty() {
                    return Ok(facts);
                }
                let (sql, params) = Self::work_card_facts_query_with_metadata(
                    layout, &scope, at, metadata, indexed, driver,
                );
                let mut statement = conn.prepare(&sql)?;
                for value in values {
                    push_card_facts(&mut statement, &params, driver, value, &mut facts)?;
                }
                // The statement's count holds every run of it since it was prepared.
                steps.add(&statement);
                Ok(sorted_card_facts(facts))
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::work_card_places`]: one statement over
    /// the open card rows at the pin, in the live-card index's id order, so it
    /// sorts nothing. It maps each card's compact row, which holds no body, and
    /// seeks its `step_of` edge; it walks no thread and no closed version. The
    /// title rides in that row, so a picker that names cards reads nothing more.
    ///
    /// # Errors
    /// A card row whose compact row is not JSON, or whose column, title or
    /// archived flag has the wrong type; storage failure.
    pub async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, SqliteError> {
        let layout = self.layout();
        let metadata = self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        let (sql, params) = Self::work_card_places_query(
            layout,
            scope,
            at,
            metadata,
            self.work_board_read_indexes(),
        );
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut places = Vec::new();
                while let Some(row) = rows.next()? {
                    let id: String = row.get(0)?;
                    let id = parse_node_id(&id)?;
                    let corrupt = |reason: String| SqliteError::WorkNodeCorrupt {
                        id: id.clone(),
                        reason,
                    };
                    let key = crate::text::blob_text(row, 1, "name")?
                        .ok_or_else(|| corrupt("card name is NULL".into()))?;
                    let content = crate::text::blob_text(row, 2, "content")?
                        .ok_or_else(|| corrupt("no compact row".into()))?;
                    let mut content: serde_json::Value = serde_json::from_str(&content)
                        .map_err(|_| corrupt("content is not valid JSON".into()))?;
                    let text = |field: &str| -> Result<Option<String>, SqliteError> {
                        match content.get(field) {
                            None | Some(serde_json::Value::Null) => Ok(None),
                            Some(serde_json::Value::String(text)) => Ok(Some(text.clone())),
                            Some(_) => Err(corrupt(format!("board {field} is not text"))),
                        }
                    };
                    let column = text("column")?;
                    let step: bool = row.get(3)?;
                    let step_column = if column.is_none() && step {
                        text("body")?
                    } else {
                        None
                    };
                    let archived = match content.get("archived") {
                        None | Some(serde_json::Value::Bool(false)) => false,
                        Some(serde_json::Value::Bool(true)) => true,
                        Some(other) => {
                            return Err(corrupt(format!("invalid board flag type {other}")));
                        }
                    };
                    // Moved out of the parsed row, so carrying it copies nothing.
                    let title = match content.get_mut("title").map(serde_json::Value::take) {
                        None | Some(serde_json::Value::Null) => None,
                        Some(serde_json::Value::String(title)) => Some(title),
                        Some(_) => return Err(corrupt("board title is not text".into())),
                    };
                    places.push(hylla_storage::WorkCardPlace {
                        id,
                        key,
                        column,
                        step_column,
                        archived,
                        title,
                    });
                }
                drop(rows);
                steps.add(&statement);
                Ok(places)
            })
            .await
    }

    /// The `(to, from)` ends of the `kind` edges into `ids` open at `at`, in no
    /// order. Each window of identities is one statement that maps these two
    /// columns and sorts nothing, so an edge costs its index entry and its own
    /// row's window check. [`edges_by_ids_at`](Self::edges_by_ids_at) maps
    /// every column and sorts each target's edges to page them, which costs
    /// several times as much per edge.
    ///
    /// # Errors
    /// An end that is not a node id; storage failure.
    pub async fn edge_ends_into_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        kind: &str,
        at: Snapshot,
    ) -> Result<Vec<(NodeId, NodeId)>, SqliteError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let (mut clauses, params) = visible_edge_predicates(
            self.into(),
            &EdgeQuery {
                scope: Some(scope.clone()),
                kinds: vec![kind.into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
        );
        // A window, never the whole list: SQLite holds the list in a temporary
        // B-tree, which spills to a file once it outgrows the temp cache.
        clauses.push("to_id IN (SELECT value FROM json_each(?))".to_owned());
        let sql = format!(
            "SELECT from_id, to_id FROM edges INDEXED BY idx_edges_into {}",
            where_clause(&clauses)
        );
        let mut keys: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
        keys.sort_unstable();
        keys.dedup();
        let width = usize::try_from(STREAM_CHUNK_ROWS.get()).unwrap_or(usize::MAX);
        let windows = keys
            .chunks(width)
            .map(|window| serde_json::to_string(window).map(Value::Text))
            .collect::<Result<Vec<Value>, _>>()?;
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut ends = Vec::new();
                for window in &windows {
                    let mut statement = conn.prepare(&sql)?;
                    let mut bound = params.clone();
                    bound.push(window.clone());
                    let mut rows = statement.query(rusqlite::params_from_iter(bound.iter()))?;
                    while let Some(row) = rows.next()? {
                        let from = parse_node_id(&row.get::<_, String>(0)?)?;
                        let to = parse_node_id(&row.get::<_, String>(1)?)?;
                        ends.push((to, from));
                    }
                    drop(rows);
                    steps.add(&statement);
                }
                Ok(ends)
            })
            .await
    }

    /// `metadata`: the compact card rows exist to read from. `indexed`: the
    /// board read indexes exist, so the read is driven by the live-card index;
    /// without the hint the planner walks every thread row of the scope.
    fn work_card_places_query(
        layout: Layout,
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        indexed: bool,
    ) -> (String, Vec<Value>) {
        let (node_clauses, node_params) = node_predicates(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
        );
        let (edge_clauses, edge_params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..EdgeQuery::default()
            },
        );
        // As in the facts read: a usable `snapshot_start` would draw the planner
        // to a range over every edge rather than the seek on `from_id`.
        let step_clauses: Vec<String> = edge_clauses
            .iter()
            .map(|clause| without_start_seek(clause.clone()))
            .collect();
        let content = if metadata {
            COMPACT_CARD_CONTENT
        } else {
            "nodes.content"
        };
        let driven_by = if indexed {
            "INDEXED BY idx_work_card_live"
        } else {
            ""
        };
        let sql = format!(
            "SELECT nodes.node_id, CAST(nodes.name AS BLOB), CAST(({content}) AS BLOB),
                 EXISTS (SELECT 1 FROM edges WHERE relation_kind = 'step_of'
                     AND edges.from_id = nodes.node_id AND {steps})
             FROM nodes {driven_by}
             WHERE kind = 'work.card' AND {nodes} AND {WORK_LIVE_END} > ?
             ORDER BY nodes.node_id",
            steps = step_clauses.join(" AND "),
            nodes = node_clauses.join(" AND "),
        );
        let mut params = edge_params;
        params.extend(node_params);
        params.push(Value::Integer(at.value()));
        (sql, params)
    }

    /// One statement holding no materialized relation, no automatic index and no
    /// sort, because each is a temp object and SQLite spills a large one to a file
    /// on every read (sqlite.org/tempfiles.html). Every card row is driven from an
    /// index and each of its facts is a correlated seek, so a read writes nothing.
    ///
    /// A read walks its cards' open windows, never an archived card of a column, a
    /// version closed before its pin, or a closed edge. Into a card it fetches `on`
    /// edges alone and through a question answers alone, so no receipt on the card or
    /// on a thread item is fetched. Each card costs one more seek, for its open windows,
    /// because a card doubled into another column is no row of this one. Each costs its
    /// raw row too, to hold what the compact row says against it.
    ///
    /// Beyond that a card pays for its own thread items' closed versions, and a run's
    /// card for its own closed edges out, once per read. Neither is another card's.
    ///
    /// `metadata`: the compact card rows exist to read from. `indexed`: the board read
    /// indexes exist, so every card row and thread seek names its index.
    fn work_card_facts_query_with_metadata(
        layout: Layout,
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        indexed: bool,
        driver: CardFactsDriver,
    ) -> (String, Vec<Value>) {
        let (node_clauses, node_params) = node_predicates(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
        );
        let (edge_clauses, edge_params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..EdgeQuery::default()
            },
        );
        // Left usable, `snapshot_start` makes the planner prefer a range over every
        // edge to the primary key's seek on `from_id`.
        let step_clauses: Vec<String> = edge_clauses
            .iter()
            .map(|clause| without_start_seek(clause.clone()))
            .collect();
        let live = Value::Integer(at.value());
        let mut params = Vec::new();
        // The seek on an index's end key sits behind each relation's own predicates.
        for _windows in 0..2 {
            params.extend(node_params.clone());
            params.push(live.clone());
        }
        params.extend(node_params);
        for _thread in 0..2 {
            params.extend(edge_params.clone());
            params.push(live.clone());
        }
        params.extend(edge_params);
        let (kind, artifact, branch) = scope_columns(scope);
        params.extend([
            Value::Text(kind.into()),
            Value::Text(artifact.into()),
            Value::Text(branch.into()),
            Value::Integer(at.value()),
            Value::Integer(Snapshot::SCALE),
            Value::Integer(Snapshot::SCALE),
        ]);
        // Without stats the planner would drive a column's cards from every row, and
        // walk a named card's closed versions on the primary key.
        let (driven_by, windows_by) = if indexed {
            let driven_by = match driver {
                CardFactsDriver::OneId => "INDEXED BY idx_work_card_live",
                CardFactsDriver::OneColumn => "INDEXED BY idx_work_card_open_place",
            };
            (driven_by, "INDEXED BY idx_work_card_live")
        } else {
            ("", "")
        };
        // With stats on a file heavy with receipts the planner drove the answers from every
        // edge at the pin, and with both indexes open to it, kept the wider one. So each
        // thread seek is named, and `CROSS JOIN` keeps the `on` edge ahead of its answers.
        let (on_index, answers_index) = if indexed {
            ("idx_work_on_into", "idx_work_answers_into")
        } else {
            ("idx_edges_into", "idx_edges_into")
        };
        // A row's own bad JSON reaches the caller as a named refusal, not a driver error.
        let raw_column =
            "CASE WHEN json_valid(card.raw) THEN json_extract(card.raw, '$.column') END";
        // A column-less card with no open step is in no column, whatever its body says,
        // so it is dropped before it can fail. One whose raw row holds a column stays,
        // so a stale compact row reaches the refusal.
        let selected = match driver {
            CardFactsDriver::OneId => "WHERE picked.node_id = ?".to_owned(),
            CardFactsDriver::OneColumn => format!(
                "WHERE picked.place = ? AND (json_extract(card.content, '$.column') IS NOT NULL
                     OR EXISTS (SELECT 1 FROM step WHERE step.from_id = picked.node_id)
                     OR {raw_column} IS NOT NULL)"
            ),
        };
        let sql = format!(
            "WITH picked AS NOT MATERIALIZED (SELECT rowid AS stored_row, node_id, snapshot_start,
                     {WORK_CARD_PLACE} AS place
                 FROM nodes {driven_by} WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ?),
             window_of AS NOT MATERIALIZED (SELECT node_id
                 FROM nodes {windows_by} WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ?),
             cards AS NOT MATERIALIZED (SELECT nodes.rowid AS stored_row, nodes.name, nodes.content AS raw,
                 CASE WHEN json_valid({COMPACT_CARD_CONTENT}) THEN {COMPACT_CARD_CONTENT} ELSE '{{}}' END AS content,
                 json_valid({COMPACT_CARD_CONTENT}) AS valid_content FROM nodes WHERE kind='work.card'),
             n AS NOT MATERIALIZED (SELECT node_id, snapshot_start FROM nodes WHERE {nodes}),
             e AS NOT MATERIALIZED (SELECT from_id, to_id, relation_kind
                 FROM edges INDEXED BY {on_index} WHERE relation_kind = 'on' AND {edges} AND {WORK_LIVE_END} > ?),
             answer_edge AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {answers_index} WHERE relation_kind = 'answers' AND {edges} AND {WORK_LIVE_END} > ?),
             step AS NOT MATERIALIZED (SELECT from_id FROM edges WHERE relation_kind = 'step_of' AND {steps})
             SELECT picked.node_id, CAST(card.name AS BLOB), CAST(json_extract(card.content, '$.column') AS BLOB),
                 CAST(CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM step WHERE step.from_id = picked.node_id)
                     THEN json_extract(card.content, '$.body') END AS BLOB),
                 json_type(card.content, '$.archived'), json_type(card.content, '$.pinned'),
                 picked.snapshot_start,
                 (SELECT MIN(snapshot_start) FROM nodes first
                     WHERE first.scope_kind = ? AND first.artifact_id = ? AND first.branch = ?
                     AND first.node_id = picked.node_id AND first.snapshot_start <= ?
                     AND (first.snapshot_start < ? OR first.snapshot_start % ? = 0)),
                 (SELECT MAX(CASE WHEN n.node_id IS NULL THEN {MISSING_THREAD_ENDPOINT} ELSE n.snapshot_start END)
                     FROM e LEFT JOIN n ON n.node_id = e.from_id
                     WHERE e.to_id = picked.node_id AND e.relation_kind = 'on'),
                 (SELECT MAX(CASE WHEN n.node_id IS NULL THEN {MISSING_THREAD_ENDPOINT} ELSE n.snapshot_start END)
                     FROM e on_edge CROSS JOIN answer_edge answer ON answer.to_id = on_edge.from_id
                     LEFT JOIN n ON n.node_id = answer.from_id
                     WHERE on_edge.to_id = picked.node_id AND on_edge.relation_kind = 'on'),
                 json_type(card.content, '$.column'),
                 CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM step WHERE step.from_id = picked.node_id)
                     THEN json_type(card.content, '$.body') END, card.valid_content,
                 CAST(picked.place AS BLOB),
                 CASE WHEN json_extract(card.content, '$.column') IS NULL THEN {raw_column} IS NOT NULL END,
                 CASE WHEN json_valid(card.raw) THEN json_type(card.raw, '$.pinned') END,
                 (SELECT count(*) FROM window_of WHERE window_of.node_id = picked.node_id)
             FROM picked JOIN cards card ON card.stored_row = picked.stored_row {selected}",
            nodes = node_clauses.join(" AND "),
            edges = edge_clauses.join(" AND "),
            steps = step_clauses.join(" AND "),
        );
        let sql = if metadata {
            sql
        } else {
            sql.replace(COMPACT_CARD_CONTENT, "nodes.content")
        };
        (sql, params)
    }

    /// Backs [`hylla_storage::Storage::work_card_orders_in`]: what each open card of
    /// `columns` gives its column's order, in id order, once each. One statement runs
    /// once per column.
    ///
    /// A card the facts read of its column refuses is refused here too, by name, save
    /// for a card name that is not UTF-8: order reads no name. A compact row whose JSON
    /// SQLite reads and `serde_json` refuses, such as one past its nesting limit, is
    /// refused here and read there.
    ///
    /// # Errors
    /// A card of these columns whose compact row is missing, not JSON or of the wrong
    /// field types, which disagrees with its raw row on its place or pin, which has two
    /// windows open at the pin, or whose thread names a row that is not there; storage
    /// failure.
    pub async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, SqliteError> {
        let layout = self.layout();
        if columns.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        let (sql, params) = Self::work_card_orders_query(
            layout,
            scope,
            at,
            metadata,
            self.work_board_read_indexes(),
        );
        let columns = columns.to_vec();
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut orders = Vec::new();
                for column in &columns {
                    push_card_orders(&mut statement, &params, column, &mut orders)?;
                }
                // The statement's count holds every run of it since it was prepared.
                steps.add(&statement);
                orders.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
                orders.dedup_by(|a, b| a.id == b.id);
                Ok(orders)
            })
            .await
    }

    /// The order read of one column, bound last. Like the facts read it holds no
    /// materialized relation, no automatic index and no sort, and every step is a seek.
    ///
    /// It reads less than the facts read of a card. The content expression runs once,
    /// and its JSON is mapped by the caller, so the compact row lookup is not repeated
    /// for each field. It reads no name and no earliest version: a card's first version
    /// is no later than its open one, so the thread's latest row alone is its activity.
    /// Whether the card has a version outside the working band, without which it is not
    /// on the board yet, is decided from the open row; only a row in the working band,
    /// which only a working pin sees, seeks its earlier versions for one. Its thread's
    /// `on` edges are walked once. Each item's row is sought from its latest version
    /// down and the seek stops at the first one the pin sees, so it reads no row past
    /// it, and only a question seeks answers: an answer edge admits no other item. A
    /// step edge is sought only for a card whose raw row holds no column, because only
    /// then can a step place it.
    ///
    /// `metadata`: the compact card rows exist to read from. `indexed`: the board read
    /// indexes exist, so the card rows and every thread seek name their index.
    fn work_card_orders_query(
        layout: Layout,
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        indexed: bool,
    ) -> (String, Vec<Value>) {
        let (node_clauses, node_params) = node_predicates(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
        );
        let (edge_clauses, edge_params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..EdgeQuery::default()
            },
        );
        // As in the facts read: a usable `snapshot_start` would draw the planner to a
        // range over every edge rather than the seek on `from_id`.
        let step_clauses: Vec<String> = edge_clauses
            .iter()
            .map(|clause| without_start_seek(clause.clone()))
            .collect();
        let live = Value::Integer(at.value());
        let (kind, artifact, branch) = scope_columns(scope);
        // In the order of the statement's placeholders.
        let mut params = node_params.clone();
        params.push(live.clone());
        params.extend(node_params.clone());
        for _thread in 0..2 {
            params.extend(edge_params.clone());
            params.push(live.clone());
        }
        params.extend(edge_params);
        params.extend([
            Value::Integer(Snapshot::SCALE),
            Value::Integer(Snapshot::SCALE),
            Value::Text(kind.into()),
            Value::Text(artifact.into()),
            Value::Text(branch.into()),
            Value::Integer(at.value()),
            Value::Integer(Snapshot::SCALE),
            Value::Integer(Snapshot::SCALE),
        ]);
        params.extend(node_params);
        params.push(live);
        let (driven_by, windows_by, on_index, answers_index) = if indexed {
            (
                "INDEXED BY idx_work_card_open_place",
                "INDEXED BY idx_work_card_live",
                "idx_work_on_into",
                "idx_work_answers_into",
            )
        } else {
            ("", "", "idx_edges_into", "idx_edges_into")
        };
        let content = if metadata {
            COMPACT_CARD_CONTENT
        } else {
            "nodes.content"
        };
        let raw_column =
            "CASE WHEN json_valid(nodes.content) THEN json_extract(nodes.content, '$.column') END";
        let sql = format!(
            "WITH window_of AS NOT MATERIALIZED (SELECT node_id
                 FROM nodes {windows_by} WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ?),
             n AS NOT MATERIALIZED (SELECT node_id, snapshot_start, kind FROM nodes WHERE {nodes}),
             e AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {on_index} WHERE relation_kind = 'on' AND {edges} AND {WORK_LIVE_END} > ?),
             answer_edge AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {answers_index} WHERE relation_kind = 'answers' AND {edges} AND {WORK_LIVE_END} > ?),
             step AS NOT MATERIALIZED (SELECT from_id FROM edges WHERE relation_kind = 'step_of' AND {steps})
             SELECT nodes.node_id, CAST(({content}) AS BLOB),
                 CASE WHEN {raw_column} IS NOT NULL THEN NULL
                     ELSE EXISTS (SELECT 1 FROM step WHERE step.from_id = nodes.node_id) END,
                 CASE WHEN json_valid(nodes.content) THEN json_type(nodes.content, '$.pinned') END,
                 nodes.snapshot_start,
                 CASE WHEN nodes.snapshot_start < ? OR nodes.snapshot_start % ? = 0 THEN 1
                     ELSE EXISTS (SELECT 1 FROM nodes first
                         WHERE first.scope_kind = ? AND first.artifact_id = ? AND first.branch = ?
                         AND first.node_id = nodes.node_id AND first.snapshot_start <= ?
                         AND (first.snapshot_start < ? OR first.snapshot_start % ? = 0)) END,
                 (SELECT MAX(COALESCE((SELECT CASE WHEN item.kind = 'work.question'
                             THEN MAX(item.snapshot_start, COALESCE((SELECT MAX(COALESCE((SELECT reply.snapshot_start
                                     FROM n reply WHERE reply.node_id = answer.from_id
                                     ORDER BY reply.snapshot_start DESC LIMIT 1), {MISSING_THREAD_ENDPOINT}))
                                 FROM answer_edge answer WHERE answer.to_id = item.node_id), 0))
                             ELSE item.snapshot_start END
                         FROM n item WHERE item.node_id = on_edge.from_id
                         ORDER BY item.snapshot_start DESC LIMIT 1), {MISSING_THREAD_ENDPOINT}))
                     FROM e on_edge WHERE on_edge.to_id = nodes.node_id),
                 (SELECT count(*) FROM window_of WHERE window_of.node_id = nodes.node_id)
             FROM nodes {driven_by}
             WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ? AND {WORK_CARD_PLACE} = ?",
            nodes = node_clauses.join(" AND "),
            edges = edge_clauses.join(" AND "),
            steps = step_clauses.join(" AND "),
        );
        (sql, params)
    }

    /// Reads a single identity with the same temporal predicates as streamed reads.
    ///
    /// # Errors
    /// Missing identity at the pin or a storage failure.
    pub async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, SqliteError> {
        let layout = self.layout();
        let query = NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        };
        let (mut clauses, mut params) = node_predicates(layout, &query);
        clauses.push("node_id = ?".to_owned());
        params.push(Value::Text(id.to_string()));
        let sql = format!(
            "SELECT {NODE_COLUMNS} FROM nodes WHERE {}",
            clauses.join(" AND ")
        );
        let scope = scope.clone();
        let id = id.clone();
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let row = rows.next()?.ok_or_else(|| SqliteError::NodeNotFound {
                    scope: scope.clone(),
                    id: id.clone(),
                })?;
                count_payload(&payload_rows);
                row_to_node(row)
            })
            .await
    }

    /// A JSON request table avoids SQL variable limits without dropping or chunking pairs.
    pub async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, SqliteError>>, SqliteError> {
        let layout = self.layout();
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let request = serde_json::to_string(pairs)?;
        let pairs = pairs.to_vec();
        let scope = scope.clone();
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                let mut statement = conn.prepare(&node_pairs_sql(layout))?;
                let mut rows = statement.query(rusqlite::params![
                    request,
                    kind,
                    artifact,
                    branch,
                    Snapshot::SCALE
                ])?;
                let mut found: Vec<Option<Result<Node, SqliteError>>> =
                    (0..pairs.len()).map(|_| None).collect();
                while let Some(row) = rows.next()? {
                    let index = usize::try_from(row.get::<_, i64>(16)?)
                        .map_err(|_| SqliteError::CorruptRow("negative pair index".into()))?;
                    let slot = found.get_mut(index).ok_or_else(|| {
                        SqliteError::CorruptRow("pair index outside request".into())
                    })?;
                    if slot.is_some() {
                        *slot = Some(Err(SqliteError::CorruptRow(format!(
                            "more than one version for pair {index}"
                        ))));
                    } else {
                        count_payload(&payload_rows);
                        *slot = Some(row_to_node(row));
                    }
                }
                Ok(found
                    .into_iter()
                    .zip(&pairs)
                    .map(|(row, (id, _))| {
                        row.unwrap_or_else(|| {
                            Err(SqliteError::NodeNotFound {
                                scope: scope.clone(),
                                id: id.clone(),
                            })
                        })
                    })
                    .collect())
            })
            .await
    }

    /// Streams every node matching `q`, cursor-drained internally — the
    /// DEFAULT read shape. A caller draining this to completion sees every
    /// matching row; there is no implicit page-size cap.
    pub fn nodes(&self, q: NodeQuery) -> BoxStream<'static, Result<Node, SqliteError>> {
        self.nodes_chunked(q, STREAM_CHUNK_ROWS)
    }

    /// Pinned identity sets share the ordinary temporal and drain predicates.
    pub fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let layout = self.layout();
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
            NODE_COLUMNS,
        );
        read.restrict_to_identities(ids);
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Streams the label of each of `ids` that `snapshot` selects in `scope`, in
    /// id order. The read is [`SqliteStorage::nodes`]'s own [`node_keyset_read`],
    /// so it keeps that read's working-band rule, narrowed to `ids` on the primary
    /// key and projected to [`NODE_LABEL_COLUMNS`]. It reads no row body, so it
    /// counts no payload row.
    pub fn node_labels_by_ids(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        snapshot: Option<SnapshotPredicate>,
    ) -> BoxStream<'static, Result<NodeLabelRow, SqliteError>> {
        let layout = self.layout();
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot,
                ..Default::default()
            },
            NODE_LABEL_COLUMNS,
        );
        read.restrict_to_identities(ids);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node_label,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// A history read narrowed to named identities, under the same committed-only rule
    /// as every other history read.
    pub fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        self.node_versions_by_ids_chunked(scope, ids, at, STREAM_CHUNK_ROWS)
    }

    /// [`SqliteStorage::node_versions_by_ids_at`] fetching `chunk_rows` rows per statement.
    pub(crate) fn node_versions_by_ids_chunked(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let layout = self.layout();
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::AtOrBefore(at)),
                ..Default::default()
            },
            NODE_COLUMNS,
        );
        read.restrict_to_identities(ids);
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            chunk_rows,
        ))
    }

    /// Compact validation payloads never replace stored or rendered content.
    pub fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let layout = self.layout();
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
            "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, snapshot_start, snapshot_end, enrichment_json, CAST(CASE WHEN NOT json_valid(nodes.content) THEN nodes.content WHEN EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation) THEN (SELECT validation_content FROM work_addressed_versions route WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.snapshot_start=nodes.snapshot_start) WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only",
        );
        read.restrict_to_identities(ids);
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            read.projection = "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, snapshot_start, snapshot_end, enrichment_json, CAST(CASE WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only";
        }
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Endpoint sets avoid one reader turn per context item.
    pub fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let read = bulk_edge_keyset_read(self, scope, ids, incoming, kinds, at);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_edge,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Receipt payload validity belongs to the Work decoder, including foreign owners.
    /// A Lean file yields only [`SqliteError::NotBuiltForLean`].
    pub fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        let layout = self.layout();
        if let Err(refused) = self.refuse_on_lean("the receipt edge read") {
            return refused_stream(refused);
        }
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let read = if self.is_compact() {
            // A Compact file keeps no Legacy receipt projection, so every
            // receipt edge into `ids` is read, as on a Legacy file whose
            // projection is not ready.
            bulk_edge_keyset_read(
                EdgeRead::work(layout),
                scope,
                ids,
                true,
                &["receipt_of".into()],
                at,
            )
        } else {
            Self::work_receipt_edge_read(layout, scope, ids, recipients, at)
        };
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_edge,
            STREAM_CHUNK_ROWS,
        ))
    }

    fn work_receipt_edge_read(
        layout: Layout,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> KeysetRead {
        let mut read = bulk_edge_keyset_read(
            EdgeRead::work(layout),
            scope,
            ids,
            true,
            &["receipt_of".into()],
            at,
        );
        let (mut clauses, params) = node_predicates(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
        );
        clauses.push("nodes.node_id = edges.from_id".into());
        clauses.push("(CASE WHEN NOT json_valid(nodes.content) THEN 1 WHEN nodes.kind != 'work.receipt' THEN json_type(nodes.content, '$.receipt') IS NULL OR json_type(nodes.content, '$.receipt') = 'null' ELSE 0 END OR EXISTS (SELECT 1 FROM work_receipt_routes route JOIN json_each(?) recipient ON recipient.value = route.recipient WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.snapshot_start=nodes.snapshot_start))".into());
        // Each statement checks readiness and source rows on one read snapshot. A list
        // spans several statements, so readiness can flip between them. That is safe:
        // every statement returns at least this reader's receipts, edges stay pinned to
        // `at`, and the Work decoder drops other owners' receipts. A flip changes how many
        // extra rows get decoded, never which items count as received.
        read.clauses.push(format!(
            "(NOT EXISTS (SELECT 1 FROM work_receipt_projection_state state WHERE state.scope_kind=edges.scope_kind AND state.artifact_id=edges.artifact_id AND state.branch=edges.branch AND state.validated_generation=state.generation) OR EXISTS (SELECT 1 FROM nodes WHERE {}))",
            clauses.join(" AND ")
        ));
        read.params.extend(params);
        read.params.push(Value::Text(
            serde_json::to_string(recipients).expect("recipients"),
        ));
        read
    }

    /// Backs [`hylla_storage::Storage::work_receipts_of_items`]: every receipt
    /// row of `items` on a Compact file, by (item, recipient), one window of
    /// identities per statement.
    pub fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'static, Result<WorkReceiptRow, SqliteError>> {
        if let Err(refused) = self.require_compact_receipts(scope) {
            return refused_stream(refused);
        }
        if items.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = work_receipt_read(vec!["item", "recipient"]);
        read.restrict_to_identities(items);
        self.work_receipt_stream(read)
    }

    /// Backs [`hylla_storage::Storage::work_receipts_of_recipients`]: every
    /// receipt row of `recipients` on a Compact file, by (recipient, item),
    /// one window of recipients per statement.
    pub fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'static, Result<WorkReceiptRow, SqliteError>> {
        if let Err(refused) = self.require_compact_receipts(scope) {
            return refused_stream(refused);
        }
        if recipients.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = work_receipt_read(vec!["recipient", "item"]);
        read.restrict_to_keys(recipients.to_vec());
        self.work_receipt_stream(read)
    }

    /// Backs [`hylla_storage::Storage::work_receipts_changed_since`]: every
    /// receipt row whose number is above `since`, by (number, item,
    /// recipient), with no upper bound.
    pub fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: Snapshot,
    ) -> BoxStream<'static, Result<WorkReceiptRow, SqliteError>> {
        if let Err(refused) = self.require_compact_receipts(scope) {
            return refused_stream(refused);
        }
        let mut read = work_receipt_read(vec!["seq", "item", "recipient"]);
        read.clauses.push("seq > ?".to_owned());
        read.params.push(Value::Integer(since.value()));
        self.work_receipt_stream(read)
    }

    /// Refuses a receipt read or write unless the file is Compact and the
    /// scope is the board's artifact scope.
    pub(crate) fn require_compact_receipts(&self, scope: &Scope) -> Result<(), SqliteError> {
        self.require_compact("the board receipt table")?;
        match scope {
            Scope::Artifact(_) => Ok(()),
            Scope::Corpus => Err(SqliteError::WorkReceiptsNeedArtifactScope),
        }
    }

    fn work_receipt_stream(
        &self,
        read: KeysetRead,
    ) -> BoxStream<'static, Result<WorkReceiptRow, SqliteError>> {
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&payload_rows);
                row_to_work_receipt(row)
            },
            STREAM_CHUNK_ROWS,
        ))
    }

    fn checked_node_read(
        &self,
        q: &NodeQuery,
        projection: &'static str,
    ) -> Result<KeysetRead, SqliteError> {
        let read = node_keyset_read(self.layout(), q, projection);
        if read.pinned_file.is_some() {
            self.refuse_on_lean("the pinned file read")?;
        }
        Ok(read)
    }

    /// [`SqliteStorage::nodes`] fetching `chunk_rows` rows per statement.
    pub(crate) fn nodes_chunked(
        &self,
        q: NodeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        if let Err(refused) = refuse_axis_filters(q.version.as_ref(), q.git.as_ref()) {
            return refused_stream(refused);
        }
        let read = match self.checked_node_read(&q, NODE_COLUMNS) {
            Ok(read) => read,
            Err(error) => return refused_stream(error),
        };
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            chunk_rows,
        ))
    }

    /// Streams the ID ONLY of every node matching `q` — the same rows and the
    /// same drain contract as [`SqliteStorage::nodes`], with the payload left
    /// in the database.
    ///
    /// A membership read (present at the pin?) discards `content` and
    /// `enrichment_json` the moment they arrive, so projecting the id column
    /// alone keeps a whole-scope drain proportional to the id set. The
    /// predicates come from the same [`node_predicates`] the row read uses, so
    /// the two answers cannot drift.
    pub fn node_ids(&self, q: NodeQuery) -> BoxStream<'static, Result<NodeId, SqliteError>> {
        if let Err(refused) = refuse_axis_filters(q.version.as_ref(), q.git.as_ref()) {
            return refused_stream(refused);
        }
        let read = match self.checked_node_read(&q, NODE_ID_COLUMN) {
            Ok(read) => read,
            Err(error) => return refused_stream(error),
        };
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node_id,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Streams what a graph drawing reads of every node `q` selects: the same
    /// rows, order and drain contract as [`SqliteStorage::nodes`], built from
    /// the same [`node_keyset_read`], with [`GRAPH_NODE_COLUMNS`] as the
    /// projection. It reads no row body, so it counts no payload row.
    pub fn graph_nodes(
        &self,
        q: NodeQuery,
    ) -> BoxStream<'static, Result<GraphNodeRow, SqliteError>> {
        self.graph_nodes_chunked(q, STREAM_CHUNK_ROWS)
    }

    /// [`SqliteStorage::graph_nodes`] fetching `chunk_rows` rows per statement.
    pub(crate) fn graph_nodes_chunked(
        &self,
        q: NodeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<GraphNodeRow, SqliteError>> {
        let read = match self.checked_node_read(&q, GRAPH_NODE_COLUMNS) {
            Ok(read) => read,
            Err(error) => return refused_stream(error),
        };
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_graph_node,
            chunk_rows,
        ))
    }

    /// Streams the ends, family and verb of every edge `q` selects: the same
    /// rows, order and drain contract as [`SqliteStorage::edges`], built from
    /// the same [`edge_keyset_read`], with [`GRAPH_EDGE_COLUMNS`] as the
    /// projection.
    pub fn graph_edges(
        &self,
        q: EdgeQuery,
    ) -> BoxStream<'static, Result<GraphEdgeRow, SqliteError>> {
        self.graph_edges_chunked(q, STREAM_CHUNK_ROWS)
    }

    /// [`SqliteStorage::graph_edges`] fetching `chunk_rows` rows per statement.
    pub(crate) fn graph_edges_chunked(
        &self,
        q: EdgeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<GraphEdgeRow, SqliteError>> {
        Box::pin(row_stream(
            self.conn.clone(),
            graph_edge_keyset_read(self, &q),
            row_to_graph_edge,
            chunk_rows,
        ))
    }

    /// Streams every open row of `scope` whose id starts with `prefix`, in id
    /// order, cursor-drained like [`SqliteStorage::nodes`]. It seeks the id range
    /// on the primary key, so its cost follows the rows it returns and not the
    /// scope's size.
    pub fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let layout = self.layout();
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            id_prefix_read(layout, scope, prefix),
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Reads one bounded page of nodes matching `q`. `limit` is the ONLY
    /// way fewer-than-all rows come back, and [`Page::truncated`] reports it
    /// explicitly.
    ///
    /// # Errors
    /// [`SqliteError::CorruptRow`] if `after` was not a cursor this adapter
    /// produced.
    pub async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, SqliteError> {
        refuse_axis_filters(q.version.as_ref(), q.git.as_ref())?;
        let read = self.checked_node_read(&q, NODE_COLUMNS)?;
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        self.keyset_page(
            read,
            ResumeKind::Node,
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            limit,
            after,
        )
        .await
    }

    /// One page of `read`: the stream's own statement and keys, so a page walk
    /// and a stream select the same rows in the same order, and a page resumes
    /// on every key the stream resumes on. A cursor carrying fewer keys than
    /// the read would skip the rest of a run of rows sharing them — every
    /// window of one identity after the first, in a history read.
    async fn keyset_page<T: Send + 'static>(
        &self,
        read: KeysetRead,
        kind: ResumeKind,
        decode: impl Fn(&Row<'_>) -> Result<T, SqliteError> + Send + Sync + 'static,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<T>, SqliteError> {
        let after = after
            .as_ref()
            .map(|cursor| ResumeKey::decode(cursor, kind, &read.keys))
            .transpose()?;
        let fetch_limit = i64::from(limit.get()) + 1;
        let (sql, params) = read.chunk_sql(after.as_ref().map(ResumeKey::values), fetch_limit)?;

        let items = self
            .conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut items = Vec::new();
                while let Some(row) = rows.next()? {
                    let key = chunk_row_key(row, &read.keys, read.keys.len())?;
                    items.push((decode(row)?, ResumeKey::new(kind, key)?));
                }
                Ok(items)
            })
            .await?;

        let page = build_page(items, limit, |(_, key)| key.clone());
        let items = page.items.into_iter().map(|(item, _)| item).collect();
        Ok(match page.next_cursor {
            Some(cursor) => Page::truncated(items, cursor),
            None => Page::complete(items),
        })
    }

    /// Streams every edge matching `q` — see [`SqliteStorage::nodes`] for the
    /// cursor-drained-by-default contract this mirrors.
    pub fn edges(&self, q: EdgeQuery) -> BoxStream<'static, Result<Edge, SqliteError>> {
        self.edges_chunked(q, STREAM_CHUNK_ROWS)
    }

    /// [`SqliteStorage::edges`] fetching `chunk_rows` rows per statement.
    pub(crate) fn edges_chunked(
        &self,
        q: EdgeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        if let Err(refused) = refuse_axis_filters(q.version.as_ref(), q.git.as_ref()) {
            return refused_stream(refused);
        }
        let read = edge_keyset_read(self, &q);
        Box::pin(row_stream(self.conn.clone(), read, row_to_edge, chunk_rows))
    }

    /// Reads one bounded page of edges matching `q` — see
    /// [`SqliteStorage::nodes_page`] for the explicit-limit/`truncated`
    /// contract this mirrors.
    ///
    /// # Errors
    /// [`SqliteError::CorruptRow`] if `after` was not a cursor this adapter
    /// produced.
    pub async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, SqliteError> {
        refuse_axis_filters(q.version.as_ref(), q.git.as_ref())?;
        let read = edge_keyset_read(self, &q);
        self.keyset_page(read, ResumeKind::Edge, row_to_edge, limit, after)
            .await
    }
}

/// The high-water aggregate of one table, as SQL text.
///
/// The inner arm, `reached`, is one endpoint seek of the table's high-water
/// index, and leaves out a row whose end is the open end: that end is no
/// snapshot any row reached. It bounds the endpoint with `<`, not `<>`: a
/// range on the index's last column keeps the aggregate a seek to one entry,
/// where `<>` walks every window of the scope. The outer arm counts a row with
/// the open end at its start. Such a row counts only when it starts above
/// `reached`, and every other row that starts there ends below its own start,
/// which no writer makes. So the arm seeks the start index above `reached` and
/// stops at the first open-end row from the top. The unary `+`
/// keeps the planner off the closed rows' index, whose open-end entries it would
/// walk one by one.
macro_rules! high_water_sql {
    ($table:literal) => {
        concat!(
            "SELECT MAX(reached, COALESCE((SELECT MAX(snapshot_start) FROM ",
            $table,
            "
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND snapshot_start > reached AND +snapshot_end = ",
            open_end!(),
            "), 0)) FROM (
     SELECT COALESCE(MAX(COALESCE(snapshot_end, snapshot_start)), 0) AS reached FROM ",
            $table,
            "
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND COALESCE(snapshot_end, snapshot_start) < ",
            open_end!(),
            "
)"
        )
    };
}

pub(crate) const HIGH_WATER_SQL: [&str; 2] = [high_water_sql!("nodes"), high_water_sql!("edges")];

/// What a Compact board file adds to the high-water mark: the greatest receipt
/// change number and the floor of numbers handed to rows since removed. A
/// Compact file is one board, so neither is filtered by scope. Each is one
/// index seek.
pub(crate) const HIGH_WATER_COMPACT_SQL: [&str; 2] = [
    "SELECT COALESCE(MAX(seq), 0) FROM work_receipts",
    "SELECT COALESCE((SELECT floor FROM work_change_floor WHERE id = 1), 0)",
];

/// The greatest snapshot any node or edge row of one scope opened or closed
/// at, closed history included, and on a Compact file the greatest receipt
/// change number ever handed out. Takes a connection so a write transaction
/// reads it under its own lock, where no other writer can move it.
///
/// # Errors
/// [`SqliteError::Backend`] on a driver/transport failure.
pub(crate) fn scope_high_water(
    conn: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    format: BoardFormat,
    reader_queries: Option<&AtomicU64>,
) -> Result<Snapshot, SqliteError> {
    let mut high = 0_i64;
    let count = || {
        if let Some(counter) = reader_queries {
            let _previous = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            });
        }
    };
    if format == BoardFormat::Compact {
        for sql in HIGH_WATER_COMPACT_SQL {
            let mut stmt = conn.prepare_cached(sql)?;
            count();
            high = high.max(stmt.query_row((), |row| row.get::<_, i64>(0))?);
        }
    }
    for sql in HIGH_WATER_SQL {
        let mut stmt = conn.prepare_cached(sql)?;
        count();
        let mut rows = stmt.query((scope_kind, artifact_id, branch))?;
        let row = rows.next()?.ok_or_else(|| {
            SqliteError::CorruptRow("high-water aggregate returned no row".to_string())
        })?;
        high = high.max(row.get::<_, i64>(0)?);
    }
    Ok(Snapshot::new(high))
}

/// Rows one statement of a stream read fetches.
///
/// Bounds the memory one chunk holds while decoded rows wait to be yielded;
/// it never bounds how many rows the stream yields. A chunk small enough to
/// keep a statement short and large enough that a whole-scope drain issues
/// few statements.
const STREAM_CHUNK_ROWS: NonZeroU32 = NonZeroU32::new(256).expect("nonzero");

/// A stream read, restated once per chunk: the projection, table and clause text
/// never change, and each chunk resumes strictly after the previous chunk's last
/// `keys`. A bulk read's identity window is the one bound value that moves.
///
/// `keys` must be unique among the rows the filters select, or a chunk
/// boundary falling inside a run of equal keys would drop the rest of the
/// run. They are NOT NULL columns, because a row-value comparison against
/// NULL is never true and would drop the row just as silently.
struct KeysetRead {
    projection: &'static str,
    table: &'static str,
    clauses: Vec<String>,
    params: Vec<Value>,
    keys: Vec<&'static str>,
    bulk: Option<BulkIdentities>,
    pinned_file: Option<(Layout, Snapshot)>,
}

/// The identities a bulk read asked for. A statement binds one window of them,
/// never the whole list: SQLite builds a temporary B-tree for the list and spills
/// it to a temp file once it outgrows the temp cache, and a read must not write.
struct BulkIdentities {
    /// Where the window's JSON list sits among the read's parameters.
    bind: usize,
    /// In byte order, which is SQLite's BINARY order, so windows ascend with the
    /// keyset and an identity is never in two of them except to resume it.
    ids: Vec<String>,
    /// Every identity before this one has returned all its rows.
    start: usize,
}

impl BulkIdentities {
    fn new(bind: usize, mut ids: Vec<String>) -> Self {
        ids.sort_unstable();
        ids.dedup();
        Self {
            bind,
            ids,
            start: 0,
        }
    }

    /// The identities the next statement binds. The window starts at the
    /// cursor's identity, not after it, because that identity can have more rows
    /// than a chunk holds; the keyset clause excludes the rows already returned.
    ///
    /// # Errors
    /// [`SqliteError::CorruptRow`] for a resume key that is not text, which no
    /// row selected by a text identity can carry, and for a negative `limit`.
    fn window(
        &self,
        after: Option<&[Value]>,
        limit: i64,
    ) -> Result<std::ops::Range<usize>, SqliteError> {
        let from = match after.and_then(<[Value]>::first) {
            None => self.start,
            Some(Value::Text(cursor)) => self.start.max(self.ids.partition_point(|id| id < cursor)),
            Some(other) => {
                return Err(SqliteError::CorruptRow(format!(
                    "a bulk read's resume key is {:?}, not text",
                    other.data_type()
                )));
            }
        };
        let width = usize::try_from(limit).map_err(|_| {
            SqliteError::CorruptRow(format!("a bulk read's chunk limit is {limit}"))
        })?;
        Ok(from..from.saturating_add(width).min(self.ids.len()))
    }
}

impl KeysetRead {
    /// Restricts the read to `ids` on its first key, which is what lets a window
    /// follow the cursor. The clause text stays one `json_each` subquery whatever
    /// the window holds, so the plan does not depend on the window.
    fn restrict_to_identities(&mut self, ids: &[NodeId]) {
        self.restrict_to_keys(ids.iter().map(|id| id.as_str().to_owned()).collect());
    }

    /// [`restrict_to_identities`](Self::restrict_to_identities) for a first key
    /// that holds text other than a node identity.
    fn restrict_to_keys(&mut self, keys: Vec<String>) {
        self.clauses.push(format!(
            "{} IN (SELECT value FROM json_each(?))",
            self.keys[0]
        ));
        self.bulk = Some(BulkIdentities::new(self.params.len(), keys));
    }

    /// One chunk's statement. The key columns follow the projection, so a
    /// decoder reading the projection by position never sees them.
    fn chunk_sql(
        &self,
        after: Option<&[Value]>,
        limit: i64,
    ) -> Result<(String, Vec<Value>), SqliteError> {
        let mut clauses = self.clauses.clone();
        let mut params = self.params.clone();
        let keys = self.keys.join(", ");
        if let Some(bulk) = &self.bulk {
            let window = bulk.window(after, limit)?;
            params.insert(
                bulk.bind,
                Value::Text(serde_json::to_string(&bulk.ids[window])?),
            );
        }
        if let Some(after) = after {
            let marks = vec!["?"; after.len()].join(", ");
            clauses.push(format!("({keys}) > ({marks})"));
            params.extend(after.iter().cloned());
        }
        let order = self
            .keys
            .iter()
            .map(|key| format!("{key} ASC"))
            .collect::<Vec<_>>()
            .join(", ");
        if let Some((layout, pin)) = self.pinned_file {
            // These disjoint seeks only narrow the candidates. Every arm keeps
            // the window predicate, including its committed successor check.
            let open = crate::window::open(layout, "");
            let closed = crate::window::in_layout!(layout, |w| w::closed!());
            let filter = where_clause(&clauses);
            let columns = self.projection;
            let bindings = params.len();
            let mut sql = format!(
                "SELECT {columns}, {keys} FROM nodes INDEXED BY idx_nodes_open_by_file \
                 {filter} AND {open} UNION ALL \
                 SELECT {columns}, {keys} FROM nodes INDEXED BY idx_nodes_closed \
                 {filter} AND {closed} AND snapshot_end > ?"
            );
            params.extend_from_within(..);
            params.push(Value::Integer(pin.value()));
            if pin.is_committed() && pin.value() > Snapshot::SCALE {
                // A working close below the pin can still be visible. Seek the
                // next occupied band, not every integer up to a caller's pin.
                // The first three bindings are the scope from node_predicates.
                let scale = Snapshot::SCALE;
                let next = format!(
                    "SELECT snapshot_end / {scale} * {scale} FROM nodes INDEXED BY idx_nodes_closed \
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND {closed} \
                     AND snapshot_end > bands.base + {scale} AND snapshot_end < ? \
                     ORDER BY snapshot_end LIMIT 1"
                );
                sql.push_str(&format!(
                    " UNION ALL SELECT * FROM (WITH RECURSIVE bands(base) AS (\
                     VALUES({scale}) UNION ALL SELECT ({next}) FROM bands WHERE base IS NOT NULL) \
                     SELECT {columns}, {keys} FROM bands CROSS JOIN nodes INDEXED BY idx_nodes_closed \
                     {filter} AND {closed} AND snapshot_end > bands.base \
                     AND snapshot_end < bands.base + {scale})"
                ));
                params.push(Value::Integer(pin.value()));
                params.extend_from_within(..bindings);
            }
            sql.push_str(&format!(" ORDER BY {order} LIMIT ?"));
            params.push(Value::Integer(limit));
            return Ok((sql, params));
        }
        params.push(Value::Integer(limit));
        Ok((
            format!(
                "SELECT {}, {keys} FROM {} {} ORDER BY {order} LIMIT ?",
                self.projection,
                self.table,
                where_clause(&clauses)
            ),
            params,
        ))
    }
}

/// Drains a read as a `Stream` of chunked keyset statements, issuing the
/// first lazily on first poll (a `fn nodes(&self, ...) -> BoxStream<'_, ...>`
/// is not `async`, so nothing can be issued before the stream exists).
///
/// Chunked rather than one cursor held across the drain, because a cursor is
/// borrowed from its statement: a stream that must be `'static` and yield
/// between steps cannot hold one on a driver whose rows borrow the statement.
/// Each chunk runs to completion and is decoded before the connection is
/// handed on.
///
/// The stream owns its handle rather than borrowing `&self`, which is what
/// lets it be `'static`.
///
/// The connection is taken per CHUNK, never across the drain: a caller that
/// writes through the same store while holding an undrained stream would
/// otherwise wait on its own stream forever. A chunk therefore never runs
/// inside an open transaction, while a write may commit between two chunks —
/// the same committed-state guarantee a paged read gives between pages.
fn row_stream<T: Send + 'static>(
    handle: Conn,
    read: KeysetRead,
    decode: impl Fn(&Row<'_>) -> Result<T, SqliteError> + Send + Sync + 'static,
    chunk_rows: NonZeroU32,
) -> impl futures::Stream<Item = Result<T, SqliteError>> {
    let state = ChunkedStream {
        handle,
        read,
        decode: Arc::new(decode),
        chunk_rows: i64::from(chunk_rows.get()),
        after: None,
        buffered: std::collections::VecDeque::new(),
        exhausted: false,
    };
    try_unfold(state, |mut state| async move {
        loop {
            if let Some(item) = state.buffered.pop_front() {
                return Ok(Some((item, state)));
            }
            if state.exhausted {
                return Ok(None);
            }
            state.fetch_chunk().await?;
        }
    })
}

/// [`row_stream`]'s state between polls: the rows decoded but not yet
/// yielded, and where the next chunk resumes.
type RowDecoder<T> = dyn Fn(&Row<'_>) -> Result<T, SqliteError> + Send + Sync;

struct ChunkedStream<T> {
    handle: Conn,
    read: KeysetRead,
    decode: Arc<RowDecoder<T>>,
    chunk_rows: i64,
    after: Option<Vec<Value>>,
    buffered: std::collections::VecDeque<T>,
    exhausted: bool,
}

impl<T: Send + 'static> ChunkedStream<T> {
    async fn fetch_chunk(&mut self) -> Result<(), SqliteError> {
        // Taken before the rows move `after`: a short chunk finishes the window
        // this statement bound, not the one the new cursor would give.
        let window_end = self
            .read
            .bulk
            .as_ref()
            .map(|bulk| bulk.window(self.after.as_deref(), self.chunk_rows))
            .transpose()?
            .map(|window| window.end);
        let (sql, params) = self
            .read
            .chunk_sql(self.after.as_deref(), self.chunk_rows)?;
        #[cfg(test)]
        record_issued_statement(&sql);
        #[cfg(test)]
        record_issued_params(&params);
        let decode = Arc::clone(&self.decode);
        let keys = self.read.keys.clone();
        let steps = self.handle.read_steps();
        let (chunk, last_key) = self
            .handle
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut chunk = Vec::new();
                let mut last_key = None;
                while let Some(row) = rows.next()? {
                    chunk.push(decode(row)?);
                    last_key = Some(chunk_row_key(row, &keys, keys.len())?);
                }
                drop(rows);
                steps.add(&stmt);
                Ok((chunk, last_key))
            })
            .await?;
        // A short chunk is the last one; a full chunk may have been the last
        // too, and the next, empty, chunk says so.
        let short = i64::try_from(chunk.len()).is_ok_and(|fetched| fetched < self.chunk_rows);
        self.exhausted = short;
        // On a bulk read a short chunk ends only its window, and an empty one
        // can be a run of absent identities with rows still after it.
        if let Some((bulk, end)) = self.read.bulk.as_mut().zip(window_end) {
            if short {
                bulk.start = end;
            }
            self.exhausted = short && end == bulk.ids.len();
        }
        self.buffered.extend(chunk);
        if last_key.is_some() {
            self.after = last_key;
        }
        Ok(())
    }
}

/// The trailing key columns [`KeysetRead::chunk_sql`] appended to `row`.
///
/// # Errors
/// [`SqliteError::CorruptRow`] for a NULL key: the next chunk's row-value
/// comparison against it would silently select nothing.
fn chunk_row_key(
    row: &Row<'_>,
    keys: &[&'static str],
    key_count: usize,
) -> Result<Vec<Value>, SqliteError> {
    let columns = row.as_ref().column_count();
    let first = columns.checked_sub(key_count).ok_or_else(|| {
        SqliteError::CorruptRow(format!(
            "a stream chunk row carries {columns} columns, fewer than its {key_count} keys"
        ))
    })?;
    (first..columns)
        .zip(keys)
        .map(|(index, key)| match row.get::<_, Value>(index)? {
            Value::Null => Err(SqliteError::CorruptRow(format!(
                "stream key column {key} is NULL"
            ))),
            value => Ok(value),
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// Statements [`row_stream`] issued on this thread, oldest first.
    ///
    /// Thread-local, not a process global: a `#[tokio::test]` runs a
    /// `current_thread` runtime, so the stream is polled on the thread that
    /// armed the slot and a concurrently-running sibling test cannot land a
    /// statement in it.
    static ISSUED_STATEMENTS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record_issued_statement(sql: &str) {
    ISSUED_STATEMENTS.with(|s| s.borrow_mut().push(sql.to_string()));
}

/// Drains the recorder, so a caller observes only the statements its own
/// read issued.
#[cfg(test)]
fn take_issued_statements() -> Vec<String> {
    ISSUED_STATEMENTS.with(|s| std::mem::take(&mut *s.borrow_mut()))
}

#[cfg(test)]
thread_local! {
    /// Parameters each statement of [`row_stream`] bound on this thread, oldest
    /// first: what the statement really received, so a test cannot be fooled
    /// by a rebuilt copy of the read.
    static ISSUED_PARAMS: std::cell::RefCell<Vec<Vec<Value>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn record_issued_params(params: &[Value]) {
    // A drain that never ends must fail here, by name, before this list fills memory.
    const MOST_STATEMENTS: usize = 50_000;
    ISSUED_PARAMS.with(|p| {
        let mut issued = p.borrow_mut();
        assert!(
            issued.len() < MOST_STATEMENTS,
            "a read issued {MOST_STATEMENTS} statements without finishing"
        );
        issued.push(params.to_vec());
    });
}

/// Drains the recorder, so a caller observes only what its own read bound.
#[cfg(test)]
fn take_issued_params() -> Vec<Vec<Value>> {
    ISSUED_PARAMS.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

/// Builds the `WHERE` predicate clauses + bound params shared by every
/// `nodes`/`nodes_page` query, from `q`'s filters.
fn node_predicates(layout: Layout, q: &NodeQuery) -> (Vec<String>, Vec<Value>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();

    if let Some(scope) = &q.scope {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        clauses.push("scope_kind = ?".to_string());
        params.push(Value::Text(scope_kind.to_string()));
        clauses.push("artifact_id = ?".to_string());
        params.push(Value::Text(artifact_id.to_string()));
        clauses.push("branch = ?".to_string());
        params.push(Value::Text(branch.to_string()));
    }

    if !q.kinds.is_empty() {
        let placeholders = vec!["?"; q.kinds.len()].join(", ");
        clauses.push(format!("kind IN ({placeholders})"));
        for kind in &q.kinds {
            params.push(Value::Text(kind.to_string()));
        }
    }

    // Denormalized `file_path` equality — with `scope`
    // present this rides `idx_nodes_open_by_file` (scope triple + file_path,
    // partial on `snapshot_end IS NULL`), the index backing the GDD
    // intersection re-ingest's "every open node in this file" read.
    if let Some(file_path) = &q.file_path {
        clauses.push("file_path = ?".to_string());
        params.push(Value::Text(file_path.as_str().to_string()));
    }

    push_snapshot_predicate(layout, &mut clauses, &mut params, q.snapshot, NODE_IDENTITY);

    (clauses, params)
}

/// Builds the `WHERE` predicate clauses + bound params shared by every
/// `edges`/`edges_page` query, from `q`'s filters.
pub(crate) fn edge_predicates(layout: Layout, q: &EdgeQuery) -> (Vec<String>, Vec<Value>) {
    visible_edge_predicates(EdgeRead::work(layout), q)
}

fn visible_edge_predicates(read: EdgeRead, q: &EdgeQuery) -> (Vec<String>, Vec<Value>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();

    if let Some(scope) = &q.scope {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        clauses.push("scope_kind = ?".to_string());
        params.push(Value::Text(scope_kind.to_string()));
        clauses.push("artifact_id = ?".to_string());
        params.push(Value::Text(artifact_id.to_string()));
        clauses.push("branch = ?".to_string());
        params.push(Value::Text(branch.to_string()));
    }

    // `EdgeQuery.kinds` filters by the edge's semantic LABEL — the
    // `relation_kind` verb when present, else the `edge_family` token
    // (mirrors `Edge::label`). The split into two physical columns is
    // transparent to callers, who still pass `imports`/`contains`/etc.
    if !q.kinds.is_empty() {
        let placeholders = vec!["?"; q.kinds.len()].join(", ");
        clauses.push(format!(
            "COALESCE(NULLIF(relation_kind, ''), edge_family) IN ({placeholders})"
        ));
        for kind in &q.kinds {
            params.push(Value::Text(kind.to_string()));
        }
    }

    if let Some(from) = &q.from {
        clauses.push("from_id = ?".to_string());
        params.push(Value::Text(from.as_str().to_string()));
    }
    if let Some(to) = &q.to {
        clauses.push("to_id = ?".to_string());
        params.push(Value::Text(to.as_str().to_string()));
    }

    push_edge_visibility(
        read.layout,
        read.role,
        &mut clauses,
        &mut params,
        q.snapshot,
    );

    (clauses, params)
}

/// Renders `clauses` as a `WHERE ...` fragment, or the empty string when
/// there are no filters at all.
fn where_clause(clauses: &[String]) -> String {
    if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    }
}

/// The stream read over `nodes` for `q`, projecting `projection`.
///
/// The row stream and the id stream both come from here with only the
/// projection differing, so the two can only ever select the same rows.
///
/// The keys run in the primary key's order — scope, identity, then
/// `snapshot_start` — so every chunk, scoped or not, seeks that index to its
/// resume point. Keyed any other way, an unscoped chunk scans and sorts the
/// whole table, and a drain costs the square of the table.
fn node_keyset_read(layout: Layout, q: &NodeQuery, projection: &'static str) -> KeysetRead {
    let (clauses, params) = node_predicates(layout, q);
    let mut keys = Vec::new();
    if q.scope.is_none() {
        keys.extend(["scope_kind", "artifact_id", "branch"]);
    }
    keys.push("node_id");
    if selects_several_windows(q.snapshot) {
        keys.push("snapshot_start");
    }
    KeysetRead {
        projection,
        table: "nodes",
        clauses,
        params,
        keys,
        bulk: None,
        pinned_file: match (&q.scope, &q.file_path, q.snapshot) {
            (Some(_), Some(_), Some(SnapshotPredicate::At(pin))) => Some((layout, pin)),
            _ => None,
        },
    }
}

/// The first string above every string that starts with `prefix`, or `None` when
/// nothing is. UTF-8 orders by code point, and ids compare by byte, so the last
/// character that has a successor is what moves.
fn id_prefix_end(prefix: &str) -> Option<String> {
    let mut end = prefix.to_owned();
    while let Some(last) = end.pop() {
        if let Some(next) = (u32::from(last) + 1..=u32::from(char::MAX)).find_map(char::from_u32) {
            end.push(next);
            return Some(end);
        }
    }
    None
}

/// The columns a Compact receipt row is decoded from, in
/// [`row_to_work_receipt`]'s order.
const WORK_RECEIPT_COLUMNS: &str = "item, recipient, delivered_at, received_at, pushed_at, seq";

/// A stream read over `work_receipts` resuming on `keys`, which are the
/// primary key's columns with the read's seek column first, so each is unique
/// and NOT NULL.
fn work_receipt_read(keys: Vec<&'static str>) -> KeysetRead {
    KeysetRead {
        projection: WORK_RECEIPT_COLUMNS,
        table: "work_receipts",
        clauses: Vec::new(),
        params: Vec::new(),
        keys,
        bulk: None,
        pinned_file: None,
    }
}

/// One receipt row. A row the table's checks should have refused (a number
/// off a committed band, no stage time, an empty text) is a corrupt row.
pub(crate) fn row_to_work_receipt(row: &Row<'_>) -> Result<WorkReceiptRow, SqliteError> {
    let item: String = row.get(0)?;
    let recipient: String = row.get(1)?;
    let stage = |index: usize| -> Result<Option<String>, SqliteError> {
        match row.get::<_, Option<String>>(index)? {
            Some(at) if at.is_empty() => Err(SqliteError::CorruptRow(format!(
                "receipt row {item} for {recipient} holds an empty stage time"
            ))),
            at => Ok(at),
        }
    };
    let (delivered_at, received_at, pushed_at) = (stage(2)?, stage(3)?, stage(4)?);
    let seq = Snapshot::new(row.get(5)?);
    if recipient.is_empty()
        || seq.value() <= 0
        || !seq.is_committed()
        || (delivered_at.is_none() && received_at.is_none() && pushed_at.is_none())
    {
        return Err(SqliteError::CorruptRow(format!(
            "receipt row {item} for {recipient:?} at {} breaks the table's shape",
            seq.value()
        )));
    }
    Ok(WorkReceiptRow {
        item: parse_node_id(&item)?,
        recipient,
        delivered_at,
        received_at,
        pushed_at,
        seq,
    })
}

/// Refuses a read that filters by the version or git axis: no row of this
/// store carries those axes yet, so the filter cannot be applied, and a read
/// that ignored it would return rows the caller asked to leave out.
fn refuse_axis_filters(
    version: Option<&VersionPredicate>,
    git: Option<&GitPredicate>,
) -> Result<(), SqliteError> {
    let axis = match (version, git) {
        (Some(_), _) => Axis::Version,
        (None, Some(_)) => Axis::Git,
        (None, None) => return Ok(()),
    };
    Err(SqliteError::AxisFilterUnsupported { axis })
}

/// A stream that yields only `refused`.
fn refused_stream<T: Send + 'static>(
    refused: SqliteError,
) -> BoxStream<'static, Result<T, SqliteError>> {
    Box::pin(futures::stream::once(async move { Err(refused) }))
}

/// The open rows of `scope` whose id starts with `prefix`, as a range the primary
/// key can seek.
fn id_prefix_read(layout: Layout, scope: &Scope, prefix: &str) -> KeysetRead {
    let mut read = node_keyset_read(
        layout,
        &NodeQuery {
            scope: Some(scope.clone()),
            ..NodeQuery::default()
        },
        NODE_COLUMNS,
    );
    read.clauses.push("node_id >= ?".to_owned());
    read.params.push(Value::Text(prefix.to_owned()));
    if let Some(end) = id_prefix_end(prefix) {
        read.clauses.push("node_id < ?".to_owned());
        read.params.push(Value::Text(end));
    }
    read
}

/// The statement [`SqliteStorage::edge_counts`] runs for `q`, and its bound
/// params.
fn edge_count_sql(read: impl Into<EdgeRead>, q: &EdgeQuery) -> (String, Vec<Value>) {
    let (mut clauses, params) = visible_edge_predicates(read.into(), q);
    if q.scope.is_some() && q.from.is_some() {
        // As in [`edge_keyset_read`]: a usable pin bound draws the planner to a
        // range over every edge opened before the pin, not the seek on `from_id`.
        for clause in &mut clauses {
            *clause = without_start_seek(std::mem::take(clause));
        }
    }
    let sql = format!(
        "SELECT edge_family, relation_kind, confidence_tier, COUNT(*) FROM edges {} \
         GROUP BY edge_family, relation_kind, confidence_tier",
        where_clause(&clauses)
    );
    (sql, params)
}

/// The stream read over `edges` for `q`; see [`node_keyset_read`].
fn edge_keyset_read(read: impl Into<EdgeRead>, q: &EdgeQuery) -> KeysetRead {
    let read = read.into();
    let (mut clauses, params) = visible_edge_predicates(read, q);
    let mut keys = Vec::new();
    if q.scope.is_none() {
        keys.extend(["scope_kind", "artifact_id", "branch"]);
    }
    let one_target = q.scope.is_some() && q.to.is_some() && q.from.is_none();
    if one_target {
        // Keyed target first, so every chunk seeks the target in an index that
        // leads with it. Keyed source first, a resumed chunk ranges over the
        // primary key from the cursor's source to the end of the scope. With
        // the target fixed, the rows come in the same order either way.
        keys.extend(["to_id", "from_id", "edge_family", "relation_kind"]);
    } else {
        keys.extend(["from_id", "to_id", "edge_family", "relation_kind"]);
    }
    let table = if one_target && q.snapshot.is_none() {
        // Each open edge into the target, sought by the target alone; the sort
        // that follows holds that target's open edges and nothing else. Left
        // to choose, the planner walks the whole scope in primary-key order to
        // spare that sort.
        "edges INDEXED BY idx_edges_open_by_to"
    } else if one_target && read.role == StoreRole::Corpus && !selects_several_windows(q.snapshot) {
        // Seek the requested target before testing either endpoint's visibility.
        "edges INDEXED BY idx_edges_into"
    } else {
        "edges"
    };
    if q.scope.is_some() && q.from.is_some() {
        // Left usable, a pin's `snapshot_start` bound draws the planner to a
        // range over every edge opened before the pin rather than the primary
        // key's seek on `from_id`.
        for clause in &mut clauses {
            *clause = without_start_seek(std::mem::take(clause));
        }
    }
    if selects_several_windows(q.snapshot) {
        keys.push("snapshot_start");
    }
    KeysetRead {
        projection: EDGE_COLUMNS,
        table,
        clauses,
        params,
        keys,
        bulk: None,
        pinned_file: None,
    }
}

/// [`edge_keyset_read`] with [`GRAPH_EDGE_COLUMNS`] as the projection: the
/// same predicates, keys and order, fewer columns.
fn graph_edge_keyset_read(layout: impl Into<EdgeRead>, q: &EdgeQuery) -> KeysetRead {
    KeysetRead {
        projection: GRAPH_EDGE_COLUMNS,
        ..edge_keyset_read(layout, q)
    }
}

fn bulk_edge_keyset_read(
    layout: impl Into<EdgeRead>,
    scope: &Scope,
    ids: &[NodeId],
    incoming: bool,
    kinds: &[String],
    at: Snapshot,
) -> KeysetRead {
    let mut read = edge_keyset_read(
        layout,
        &EdgeQuery {
            scope: Some(scope.clone()),
            kinds: kinds.iter().map(|kind| kind.as_str().into()).collect(),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..Default::default()
        },
    );
    // Target-first pagination avoids sorting every matching target again per chunk.
    if incoming {
        read.table = "edges INDEXED BY idx_edges_into";
        read.keys = vec!["to_id", "from_id", "edge_family", "relation_kind"];
    } else {
        // Left usable, `snapshot_start` draws the planner to a range over every
        // edge opened before the pin, a bloom filter and a sort, rather than
        // the primary key's seek on each `from_id`.
        for clause in &mut read.clauses {
            *clause = without_start_seek(std::mem::take(clause));
        }
    }
    read.restrict_to_identities(ids);
    read
}

/// Whether `pred` can select more than one window of one identity, which is
/// what decides whether `snapshot_start` belongs in a stream's keys.
///
/// HEAD and a point-in-time read select at most one window per identity, and
/// keying them on the identity alone is what keeps a revision committed
/// between two chunks from yielding one node twice: its successor window
/// shares the identity the stream already passed. A range read selects every
/// window it covers, so it needs `snapshot_start` to tell them apart.
fn selects_several_windows(pred: Option<SnapshotPredicate>) -> bool {
    match pred {
        None | Some(SnapshotPredicate::At(_)) => false,
        Some(
            SnapshotPredicate::Before(_)
            | SnapshotPredicate::AtOrBefore(_)
            | SnapshotPredicate::After(_)
            | SnapshotPredicate::AtOrAfter(_)
            | SnapshotPredicate::ClosedAfter(_),
        ) => true,
    }
}

/// Reconstructs a [`Scope`] from the `(scope_kind, artifact_id, branch)`
/// columns every `nodes`/`edges` row carries — the inverse of
/// [`crate::scope_columns`].
///
/// # Errors
/// [`SqliteError::CorruptRow`] if `scope_kind` is neither `"artifact"` nor
/// `"corpus"`, or the stored `artifact_id`/`branch` no longer construct a
/// valid [`ArtifactRef`] — both would mean the row was written by something
/// other than [`crate::apply`]'s own writer, which always stores
/// well-formed columns.
pub(crate) fn scope_from_columns(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<Scope, SqliteError> {
    match scope_kind {
        "artifact" => {
            let r = ArtifactRef::new(artifact_id, branch)
                .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
            Ok(Scope::Artifact(r))
        }
        "corpus" => Ok(Scope::Corpus),
        other => Err(SqliteError::CorruptRow(format!(
            "unknown stored scope_kind: {other:?}"
        ))),
    }
}

/// Reconstructs the [`NodeId`] a stored `node_id`/`from_id`/`to_id` column
/// value represents.
///
/// [`NodeId`] has no public raw-string constructor: every id goes through
/// [`NodeIdBuilder`], so producers cannot hand-format one. A stored id is
/// always what [`NodeIdBuilder`] wrote: `"<artifact_id>@<branch>"`,
/// optionally followed by `"/<rest>"`, and the rest round-trips as one
/// `segment()` call. The artifact id may itself hold an `@` (a local path
/// such as `/Users/me/Drive-me@mail.com/repo`), and so may the branch and the
/// rest, so the text alone does not say which `@` is the boundary. Every
/// split into a valid artifact id and branch replays to the same bytes, so the
/// first `@` that gives one is taken; the boundary the id was written at
/// always gives one.
pub(crate) fn parse_node_id(raw: &str) -> Result<NodeId, SqliteError> {
    raw.match_indices('@')
        .find_map(|(at, _)| {
            let after_at = &raw[at + 1..];
            let (branch, rest) = match after_at.split_once('/') {
                Some((branch, rest)) => (branch, Some(rest)),
                None => (after_at, None),
            };
            let artifact = ArtifactRef::new(&raw[..at], branch).ok()?;
            let builder = NodeIdBuilder::new(&artifact);
            Some(match rest {
                Some(segment) => builder.segment(segment).build(),
                None => builder.build(),
            })
        })
        .ok_or_else(|| {
            SqliteError::CorruptRow(format!(
                "stored node id has no '@' between a valid artifact id and branch: {raw:?}"
            ))
        })
}

/// Maps a stored `edges.confidence_tier` column value back to
/// [`ConfidenceTier`] — the inverse of `crate::apply::confidence_tier_str`.
///
/// # Errors
/// [`SqliteError::CorruptRow`] on any value other than the three the writer
/// ever stores (`crate::apply` is this column's only writer).
fn confidence_tier_from_str(raw: &str) -> Result<ConfidenceTier, SqliteError> {
    match raw {
        "EXTRACTED" => Ok(ConfidenceTier::Extracted),
        "INFERRED" => Ok(ConfidenceTier::Inferred),
        "AMBIGUOUS" => Ok(ConfidenceTier::Ambiguous),
        other => Err(SqliteError::CorruptRow(format!(
            "unknown stored confidence_tier: {other:?}"
        ))),
    }
}

/// What drives the card rows of one facts statement.
#[derive(Clone, Copy)]
enum CardFactsDriver {
    /// The one card the bound value names.
    OneId,
    /// The open cards of the one column the bound value names.
    OneColumn,
}

/// Stands in a thread's activity for a row an open edge names and no row holds. One
/// aggregate carries both answers, so each edge is walked once. No write stamps this
/// value: it is the far end of the snapshot range.
const MISSING_THREAD_ENDPOINT: i64 = i64::MAX;

/// Runs one facts statement. A failure says which row, wherever in the row the fault
/// is, because the person finds the row from it; a driver failure says nothing of one.
fn push_card_facts(
    statement: &mut rusqlite::Statement<'_>,
    params: &[Value],
    driver: CardFactsDriver,
    value: String,
    facts: &mut Vec<hylla_storage::WorkCardFacts>,
) -> Result<(), SqliteError> {
    let column_read = matches!(driver, CardFactsDriver::OneColumn).then(|| value.clone());
    let bound = params
        .iter()
        .cloned()
        .chain(std::iter::once(Value::Text(value)));
    let mut rows = statement.query(rusqlite::params_from_iter(bound))?;
    while let Some(row) = rows.next()? {
        // No committed version through the pin: not on the board yet.
        if row.get::<_, Option<i64>>(7)?.is_none() {
            continue;
        }
        let id = parse_node_id(&row.get::<_, String>(0)?)?;
        let fact =
            card_facts_from(row, &id, column_read.as_deref()).map_err(|error| match error {
                SqliteError::CorruptRow(reason) => SqliteError::WorkNodeCorrupt {
                    id: id.clone(),
                    reason,
                },
                other => other,
            })?;
        facts.push(fact);
    }
    Ok(())
}

/// Runs the order statement for one column. A failure names the row, as the facts
/// read's does.
fn push_card_orders(
    statement: &mut rusqlite::Statement<'_>,
    params: &[Value],
    column: &str,
    orders: &mut Vec<hylla_storage::WorkCardOrder>,
) -> Result<(), SqliteError> {
    let bound = params
        .iter()
        .cloned()
        .chain(std::iter::once(Value::Text(column.to_owned())));
    let mut rows = statement.query(rusqlite::params_from_iter(bound))?;
    while let Some(row) = rows.next()? {
        // No committed version through the pin: not on the board yet.
        if !row.get::<_, bool>(5)? {
            continue;
        }
        let id = parse_node_id(&row.get::<_, String>(0)?)?;
        match card_order_from(row, &id, column) {
            Ok(Some(order)) => orders.push(order),
            Ok(None) => {}
            Err(SqliteError::CorruptRow(reason)) => {
                return Err(SqliteError::WorkNodeCorrupt { id, reason });
            }
            Err(other) => return Err(other),
        }
    }
    Ok(())
}

/// One card's order fields from the read of `column`, its faults unnamed so the
/// caller can name its row. `None` for a row that is in no column: no column in
/// either row and no open step, though its body names this one. The checks are
/// those [`card_facts_from`] and [`check_card_place`] make of a column's row, so
/// both reads refuse the same rows.
fn card_order_from(
    row: &Row<'_>,
    id: &NodeId,
    column: &str,
) -> Result<Option<hylla_storage::WorkCardOrder>, SqliteError> {
    // NULL when the raw row holds a column, so no step was sought.
    let step: Option<bool> = row.get(2)?;
    // `None`: no compact row. `Some(None)`: a compact row that is not JSON, which,
    // as in the facts read, names no column, so the row may be in none.
    let parsed: Option<Option<serde_json::Value>> = match row.get_ref(1)? {
        rusqlite::types::ValueRef::Null => None,
        rusqlite::types::ValueRef::Blob(bytes) | rusqlite::types::ValueRef::Text(bytes) => {
            Some(serde_json::from_slice(bytes).ok())
        }
        _ => Some(None),
    };
    let compact_has_column = matches!(
        &parsed,
        Some(Some(content)) if content.get("column").is_some_and(|value| !value.is_null())
    );
    if !compact_has_column && step == Some(false) {
        return Ok(None);
    }
    let content = match parsed {
        None => return Err(SqliteError::CorruptRow("no compact row".into())),
        Some(None) => {
            return Err(SqliteError::CorruptRow("content is not valid JSON".into()));
        }
        Some(Some(content)) => content,
    };
    let flag = |field: &str| -> Result<bool, SqliteError> {
        match content.get(field) {
            None | Some(serde_json::Value::Bool(false)) => Ok(false),
            Some(serde_json::Value::Bool(true)) => Ok(true),
            Some(other) => Err(SqliteError::CorruptRow(format!(
                "invalid board flag type {other}"
            ))),
        }
    };
    let archived = flag("archived")?;
    let pinned = flag("pinned")?;
    let text = |field: &str, null_is_none: bool| -> Result<Option<String>, SqliteError> {
        match content.get(field) {
            None => Ok(None),
            Some(serde_json::Value::Null) if null_is_none => Ok(None),
            Some(serde_json::Value::String(text)) => Ok(Some(text.clone())),
            Some(_) => Err(SqliteError::CorruptRow("board column is not text".into())),
        }
    };
    let own_column = text("column", true)?;
    // A body that is JSON null names no column, and the facts read refuses it too.
    let step_column = if own_column.is_none() && step == Some(true) {
        text("body", false)?
    } else {
        None
    };
    let raw_pinned = match row.get::<_, Option<String>>(3)?.as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        other => {
            return Err(SqliteError::CorruptRow(format!(
                "invalid board flag type {other:?}"
            )));
        }
    };
    if pinned != raw_pinned {
        return Err(SqliteError::CorruptRow(format!(
            "the compact row says pinned {pinned}, and the raw row says pinned {raw_pinned}"
        )));
    }
    let compact = own_column.as_deref().or(step_column.as_deref());
    if archived || compact != Some(column) {
        return Err(SqliteError::CorruptRow(format!(
            "the read of column {column:?} found this row, and its compact row says column \
             {compact:?}, archived {archived}"
        )));
    }
    if row.get::<_, i64>(7)? > 1 {
        return Err(SqliteError::CorruptRow(
            "two windows open at the pin".into(),
        ));
    }
    let current_start: i64 = row.get(4)?;
    let activity: Option<i64> = row.get(6)?;
    if activity == Some(MISSING_THREAD_ENDPOINT) {
        return Err(SqliteError::CorruptRow(
            "board activity has a missing thread endpoint".into(),
        ));
    }
    Ok(Some(hylla_storage::WorkCardOrder {
        id: id.clone(),
        column: own_column,
        step_column,
        archived,
        pinned,
        active: Snapshot::new(activity.map_or(current_start, |at| at.max(current_start))),
    }))
}

/// In id order, once each: the statements hold no sort of their own, and a selection
/// may name one card twice, which reads one row twice.
fn sorted_card_facts(
    mut facts: Vec<hylla_storage::WorkCardFacts>,
) -> Vec<hylla_storage::WorkCardFacts> {
    facts.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    facts.dedup_by(|a, b| a.id == b.id);
    facts
}

/// The least text above every text that starts with `start`, in the code point order
/// SQLite's byte comparison of UTF-8 gives. `None` when no text is above them.
fn text_above_prefix(start: &str) -> Option<String> {
    let mut chars: Vec<char> = start.chars().collect();
    while let Some(last) = chars.pop() {
        let next = match last {
            '\u{D7FF}' => Some('\u{E000}'),
            other => char::from_u32(u32::from(other) + 1),
        };
        if let Some(next) = next {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

/// Every id at any version that starts with `start`, once each, in order: one seek on
/// the primary key per id, so no row's content and no closed version is read, and this
/// finds a card by its key's start at the cost of the matches alone.
fn node_ids_starting(
    conn: &rusqlite::Connection,
    scope: &Scope,
    start: &str,
) -> Result<Vec<String>, SqliteError> {
    let (sql, mut params) = node_ids_starting_query(scope, start);
    let mut statement = conn.prepare(&sql)?;
    let mut ids = Vec::new();
    loop {
        let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
        let Some(row) = rows.next()? else {
            return Ok(ids);
        };
        let id: String = row.get(0)?;
        // The least text above this id, so the next seek lands past all its versions.
        params[NEXT_ID_BOUND] = Value::Text(format!("{id}\0"));
        ids.push(id);
    }
}

/// Where in [`node_ids_starting_query`]'s parameters the next id's lower bound sits.
const NEXT_ID_BOUND: usize = 3;

fn node_ids_starting_query(scope: &Scope, start: &str) -> (String, Vec<Value>) {
    let (kind, artifact, branch) = scope_columns(scope);
    let above = text_above_prefix(start);
    let mut sql = "SELECT node_id FROM nodes
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id >= ?4"
        .to_owned();
    if above.is_some() {
        sql.push_str(" AND node_id < ?5");
    }
    sql.push_str(" ORDER BY node_id LIMIT 1");
    let mut params = vec![
        Value::Text(kind.into()),
        Value::Text(artifact.into()),
        Value::Text(branch.into()),
        Value::Text(start.to_owned()),
    ];
    params.extend(above.map(Value::Text));
    (sql, params)
}

/// One card's compact facts, its faults unnamed so the caller can name its row.
/// `column_read` is the column the statement sought, on a column's read.
fn card_facts_from(
    row: &Row<'_>,
    id: &NodeId,
    column_read: Option<&str>,
) -> Result<hylla_storage::WorkCardFacts, SqliteError> {
    match row.get::<_, Option<bool>>(12)? {
        // A ready projection holds one compact row for each card version.
        None => return Err(SqliteError::CorruptRow("no compact row".into())),
        Some(false) => {
            return Err(SqliteError::CorruptRow("content is not valid JSON".into()));
        }
        Some(true) => {}
    }
    let flag = |index| -> Result<bool, SqliteError> {
        match row.get::<_, Option<String>>(index)?.as_deref() {
            None | Some("false") => Ok(false),
            Some("true") => Ok(true),
            other => Err(SqliteError::CorruptRow(format!(
                "invalid board flag type {other:?}"
            ))),
        }
    };
    let current_start: i64 = row.get(6)?;
    let activity = row
        .get::<_, Option<i64>>(8)?
        .max(row.get::<_, Option<i64>>(9)?);
    if activity == Some(MISSING_THREAD_ENDPOINT) {
        return Err(SqliteError::CorruptRow(
            "board activity has a missing thread endpoint".into(),
        ));
    }
    let column_type: Option<String> = row.get(10)?;
    let step_type: Option<String> = row.get(11)?;
    if !matches!(column_type.as_deref(), None | Some("null" | "text"))
        || !matches!(step_type.as_deref(), None | Some("text"))
    {
        return Err(SqliteError::CorruptRow("board column is not text".into()));
    }
    if row.get::<_, i64>(16)? > 1 {
        return Err(SqliteError::CorruptRow(
            "two windows open at the pin".into(),
        ));
    }
    let facts = hylla_storage::WorkCardFacts {
        id: id.clone(),
        key: crate::text::blob_text(row, 1, "name")?
            .ok_or_else(|| SqliteError::CorruptRow("card name is NULL".into()))?,
        column: crate::text::blob_text(row, 2, "column")?,
        step_column: crate::text::blob_text(row, 3, "step column")?,
        archived: flag(4)?,
        pinned: flag(5)?,
        current_start: Snapshot::new(current_start),
        first_start: Snapshot::new(row.get(7)?),
        thread_latest: Snapshot::new(activity.map_or(current_start, |at| at.max(current_start))),
    };
    check_card_place(
        &facts,
        crate::text::blob_text(row, 13, "place")?.as_deref(),
        row.get::<_, Option<bool>>(14)?.unwrap_or(false),
        flag(15)?,
        column_read,
    )?;
    Ok(facts)
}

/// Refuses a card whose compact row and raw row disagree on where it sits. The raw row
/// decides which column's read finds a card and the compact row decides what that read
/// returns, so a disagreement would file the card under another column, put it on top of
/// one, or lose it from a move's order, with no error.
///
/// No write makes any of these rows. The check stops short of what only damage or a
/// forged row holds: two archived rows that name different columns, because an archived
/// card holds no place and its raw column is not read; a run's card whose compact row
/// lost its body, outside a column's read; a raw row with no column and a compact row
/// with one that matches its body; and a compact row that names another column, on the
/// read of that column, because the raw row is the seek key and the read never holds
/// the row.
///
/// # Errors
/// [`SqliteError::CorruptRow`] saying what each row holds.
fn check_card_place(
    facts: &hylla_storage::WorkCardFacts,
    raw_place: Option<&str>,
    raw_has_column: bool,
    raw_pinned: bool,
    column_read: Option<&str>,
) -> Result<(), SqliteError> {
    if facts.pinned != raw_pinned {
        return Err(SqliteError::CorruptRow(format!(
            "the compact row says pinned {}, and the raw row says pinned {raw_pinned}",
            facts.pinned
        )));
    }
    let compact = facts.column.as_deref().or(facts.step_column.as_deref());
    let agrees = if facts.archived {
        raw_place.is_none()
    } else if compact.is_some() {
        compact == raw_place
    } else {
        !raw_has_column
    };
    if !agrees {
        return Err(SqliteError::CorruptRow(format!(
            "the compact row says column {compact:?}, archived {}, and the raw row's place is \
             {raw_place:?}",
            facts.archived
        )));
    }
    if let Some(column) = column_read
        && (facts.archived || compact != Some(column))
    {
        return Err(SqliteError::CorruptRow(format!(
            "the read of column {column:?} found this row, and its compact row says column \
             {compact:?}, archived {}",
            facts.archived
        )));
    }
    Ok(())
}

/// Reconstructs a [`Node`] from one row of a `NODE_COLUMNS`-shaped `SELECT`.
pub(crate) fn row_to_node(row: &Row<'_>) -> Result<Node, SqliteError> {
    let scope_kind: String = row.get(0)?;
    let artifact_id: String = row.get(1)?;
    let branch: String = row.get(2)?;
    let node_id: String = row.get(3)?;
    // `kind`/`name` are NOT NULL in the schema, so a NULL here is corruption
    // rather than an absent value.
    let kind = crate::text::blob_text(row, 4, "kind")?
        .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
    let name = crate::text::blob_text(row, 5, "name")?
        .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?;
    let locator_json: Option<String> = row.get(6)?;
    let snapshot_start: i64 = row.get(7)?;
    let snapshot_end: Option<i64> = row.get(8)?;
    let enrichment_json: Option<String> = row.get(9)?;
    let content = crate::text::blob_text(row, 10, "content")?;
    // NULL veracity hydrates to `None` (no external fact asserted) — the
    // truthful legacy value for pre-veracity rows; `f64`→`f32` narrowing is
    // exact for the `[0.0, 1.0]` weights `apply` validates and writes.
    let veracity: Option<f64> = row.get(11)?;
    // Over-cap embed-reject flag (E4C-0): INTEGER 0/1 hydrates to `bool` via
    // `!= 0`, the round-trip counterpart to `apply_node`'s `i64::from(bool)`
    // write. NOT NULL DEFAULT 0 in the schema, so a legacy row reads `false`.
    let embedding_rejected: bool = row.get::<_, i64>(12)? != 0;
    let external_calls_json: Option<String> = row.get(13)?;
    let split_label = split_label_from(row.get(14)?)?;
    let structural_only = structural_only_from(row.get(15)?)?;

    let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
    let id = parse_node_id(&node_id)?;
    let locator = locator_json
        .map(|json| serde_json::from_str::<Locator>(&json))
        .transpose()?;
    let enrichment = enrichment_json
        .map(|json| serde_json::from_str::<Enrichment>(&json))
        .transpose()?;

    Ok(Node {
        core: NodeCore {
            id,
            scope,
            kind: kind.into(),
            name: name.into(),
            locator,
            content,
            #[allow(clippy::cast_possible_truncation)]
            veracity: veracity.map(|v| v as f32),
            embedding_rejected,
            external_calls: external_calls_json
                .map(|json| serde_json::from_str(&json))
                .transpose()?
                .unwrap_or_default(),
            split_label,
            structural_only,
        },
        version: SnapshotWindow {
            snapshot_start: Snapshot::new(snapshot_start),
            snapshot_end: end_from_stored(snapshot_end).map(Snapshot::new),
        },
        enrichment,
        position: None,
    })
}

/// Reconstructs a [`NodeId`] from one row of a `NODE_ID_COLUMN`-shaped
/// `SELECT` — the id half of [`row_to_node`], parsed by the SAME
/// [`parse_node_id`] so a corrupt id fails loud identically on both reads.
fn row_to_node_id(row: &Row<'_>) -> Result<NodeId, SqliteError> {
    let node_id: String = row.get(0)?;
    parse_node_id(&node_id)
}

/// The stored span columns as one [`ContainsSpan`]: all three NULL is no
/// span; a partial or negative triple is a corrupt row, never a guessed span.
fn span_from_columns(
    ordinal: Option<i64>,
    start: Option<i64>,
    end: Option<i64>,
) -> Result<Option<ContainsSpan>, SqliteError> {
    match (ordinal, start, end) {
        (None, None, None) => Ok(None),
        (Some(o), Some(s), Some(e)) => {
            let corrupt = || {
                SqliteError::CorruptRow(format!(
                    "stored edge span out of range: ordinal={o} start={s} end={e}"
                ))
            };
            Ok(Some(ContainsSpan {
                ordinal: u32::try_from(o).map_err(|_| corrupt())?,
                start: u64::try_from(s).map_err(|_| corrupt())?,
                end: u64::try_from(e).map_err(|_| corrupt())?,
            }))
        }
        (o, s, e) => Err(SqliteError::CorruptRow(format!(
            "stored edge span is partial: ordinal={o:?} start={s:?} end={e:?}"
        ))),
    }
}

/// Reconstructs an [`Edge`] from one row of an `EDGE_COLUMNS`-shaped
/// `SELECT`.
fn row_to_edge(row: &Row<'_>) -> Result<Edge, SqliteError> {
    let scope_kind: String = row.get(0)?;
    let artifact_id: String = row.get(1)?;
    let branch: String = row.get(2)?;
    let from_id: String = row.get(3)?;
    let to_id: String = row.get(4)?;
    let edge_family: String = row.get(5)?;
    let relation_kind: String = row.get(6)?;
    let algo_provenance: String = row.get(7)?;
    let confidence: f64 = row.get(8)?;
    let confidence_tier: String = row.get(9)?;
    let snapshot_start: i64 = row.get(10)?;
    let snapshot_end: Option<i64> = row.get(11)?;
    // NULL veracity → `None`; production never writes `Some` on edges yet
    // (EG1-gated), but the column round-trips faithfully regardless.
    let veracity: Option<f64> = row.get(12)?;
    let span = span_from_columns(row.get(13)?, row.get(14)?, row.get(15)?)?;

    let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
    let from = parse_node_id(&from_id)?;
    let to = parse_node_id(&to_id)?;
    let edge_family = EdgeFamily::from_token(&edge_family).ok_or_else(|| {
        SqliteError::CorruptRow(format!("unknown stored edge_family: {edge_family:?}"))
    })?;
    // Empty-string sentinel decodes back to `None` (contains /
    // defines_value_of); any non-empty value is the `depends_on` verb.
    let relation_kind = (!relation_kind.is_empty()).then(|| relation_kind.into());
    let confidence_tier = confidence_tier_from_str(&confidence_tier)?;

    let edge = Edge {
        from,
        to,
        edge_family,
        relation_kind,
        scope,
        algo_provenance: algo_provenance.into(),
        #[allow(clippy::cast_possible_truncation)]
        confidence: confidence as f32,
        confidence_tier,
        #[allow(clippy::cast_possible_truncation)]
        veracity: veracity.map(|v| v as f32),
        version: SnapshotWindow {
            snapshot_start: Snapshot::new(snapshot_start),
            snapshot_end: end_from_stored(snapshot_end).map(Snapshot::new),
        },
        span,
    };
    // Fail loud: never yield a family/relation_kind combo the model rejects —
    // a corrupt row (e.g. relation_kind stored on a `contains` edge) surfaces
    // as CorruptRow, not a silently-invalid Edge handed to callers.
    edge.validate()
        .map_err(|e| SqliteError::CorruptRow(format!("invalid stored edge: {e}")))?;
    Ok(edge)
}

/// Reads one row of a `GRAPH_NODE_COLUMNS`-shaped `SELECT`, failing on a
/// NULL kind or name and a corrupt id exactly as [`row_to_node`] does.
fn row_to_graph_node(row: &Row<'_>) -> Result<GraphNodeRow, SqliteError> {
    let node_id: String = row.get(0)?;
    let kind = crate::text::blob_text(row, 1, "kind")?
        .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
    let name = crate::text::blob_text(row, 2, "name")?
        .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?;
    let enriched: bool = row.get::<_, i64>(3)? != 0;
    Ok(GraphNodeRow {
        id: parse_node_id(&node_id)?,
        kind,
        name,
        enriched,
    })
}

/// Reads one row of a `NODE_LABEL_COLUMNS`-shaped `SELECT`, failing on a NULL
/// kind or name and a corrupt id exactly as [`row_to_node`] does, and reading
/// the veracity as [`row_to_node`] reads it.
fn row_to_node_label(row: &Row<'_>) -> Result<NodeLabelRow, SqliteError> {
    let node_id: String = row.get(0)?;
    let kind = crate::text::blob_text(row, 1, "kind")?
        .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
    let name = crate::text::blob_text(row, 2, "name")?
        .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?;
    let veracity: Option<f64> = row.get(3)?;
    Ok(NodeLabelRow {
        id: parse_node_id(&node_id)?,
        kind,
        name,
        #[allow(clippy::cast_possible_truncation)]
        veracity: veracity.map(|v| v as f32),
    })
}

/// Reads one row of a `GRAPH_EDGE_COLUMNS`-shaped `SELECT`. The family and
/// verb are checked against each other as [`row_to_edge`] checks them, so a
/// row no writer makes fails loud here too.
fn row_to_graph_edge(row: &Row<'_>) -> Result<GraphEdgeRow, SqliteError> {
    let from_id: String = row.get(0)?;
    let to_id: String = row.get(1)?;
    let edge_family: String = row.get(2)?;
    let relation_kind: String = row.get(3)?;
    let edge_family = EdgeFamily::from_token(&edge_family).ok_or_else(|| {
        SqliteError::CorruptRow(format!("unknown stored edge_family: {edge_family:?}"))
    })?;
    // The empty string stands for no verb, as in `row_to_edge`.
    let relation_kind = (!relation_kind.is_empty()).then_some(relation_kind);
    edge_family
        .validate_relation_kind(relation_kind.as_deref())
        .map_err(|e| SqliteError::CorruptRow(format!("invalid stored edge: {e}")))?;
    Ok(GraphEdgeRow {
        from: parse_node_id(&from_id)?,
        to: parse_node_id(&to_id)?,
        edge_family,
        relation_kind,
    })
}

#[cfg(test)]
mod tests {
    use hylla_test_support::rows::open_sql;
    use std::num::NonZeroU32;

    use futures::StreamExt;
    use hylla_model::{
        ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier as Tier, Snapshot, SnapshotPredicate,
        VersionPoint,
    };
    use hylla_test_support::fixtures::{make_changeset, make_many_nodes, make_node, test_artifact};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    /// A repository with no remote has its local path as its id, and a path
    /// may hold an `@`; each stored id still reads back as written.
    #[test]
    fn a_stored_node_id_reads_back_whole_when_its_artifact_path_holds_an_at() {
        // (name, artifact id, branch, the segment below the artifact)
        let cases = [
            ("a remote id", "github.com/me/foo", "main", Some("src/f.rs")),
            ("a path", "/Users/me/repo", "main", Some("src/f.rs")),
            (
                "an @ inside a folder name",
                "/Users/me/Drive-me@mail.com/repo",
                "main",
                Some("src/f.rs"),
            ),
            (
                "a path under the home folder with an @",
                "~/a@b/repo",
                "main",
                Some("src/f.rs"),
            ),
            (
                "an @ ending a folder name",
                "/Users/me/old@/repo",
                "main",
                Some("src/f.rs"),
            ),
            (
                "an @ ending the last folder name",
                "/Users/me/repo@",
                "main",
                Some("src/f.rs"),
            ),
            (
                "the root of a path with an @",
                "/Users/me/old@/repo",
                "main",
                None,
            ),
            (
                "an @ starting a folder name, a branch with a slash",
                "/Users/me/@work/repo",
                "feature/x",
                Some("img/a@2x.png"),
            ),
            (
                "an @ in a file segment",
                "/Users/me/repo",
                "main",
                Some("node_modules/@types/x.d.ts"),
            ),
        ];
        for (name, artifact_id, branch, segment) in cases {
            let artifact = ArtifactRef::new(artifact_id, branch).expect(name);
            let builder = NodeIdBuilder::new(&artifact);
            let id = match segment {
                Some(segment) => builder.segment(segment).build(),
                None => builder.build(),
            };
            let got = parse_node_id(id.as_str()).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(got, id, "{name}");
        }
    }

    /// A stored id with no `@` that leaves text on both sides is refused.
    #[test]
    fn a_stored_node_id_with_no_artifact_and_branch_is_a_corrupt_row() {
        for raw in ["no-at/x", "x@", "@main/x", "x@/y", "/a@/b@/c"] {
            assert!(
                matches!(parse_node_id(raw), Err(SqliteError::CorruptRow(_))),
                "{raw:?}"
            );
        }
    }

    /// A store that holds board data, opened in the role the board opens it in.
    async fn work_store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    #[tokio::test]
    async fn a_query_with_a_version_or_git_axis_filter_is_refused_never_unfiltered() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let nodes = vec![
            make_node(&artifact, "a", at.value()),
            make_node(&artifact, "b", at.value()),
        ];
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = vec![edge_between(&artifact, "a", "b", at.value())];
        storage.apply(changes).await.expect("fixture");
        let version = VersionPredicate::at(VersionPoint::release(1)).expect("version");
        let git = GitPredicate::at(1_700_000_000).expect("git");
        let limit = NonZeroU32::new(10).expect("non-zero");
        let refused = |axis: Axis| {
            move |err: SqliteError| {
                assert!(
                    matches!(err, SqliteError::AxisFilterUnsupported { axis: got } if got == axis),
                    "{err:?}"
                );
            }
        };
        for (version, git, axis) in [
            (Some(version.clone()), None, Axis::Version),
            (None, Some(git), Axis::Git),
            (Some(version.clone()), Some(git), Axis::Version),
        ] {
            let nodes = NodeQuery {
                scope: Some(scope.clone()),
                version: version.clone(),
                git,
                ..NodeQuery::default()
            };
            let edges = EdgeQuery {
                scope: Some(scope.clone()),
                version: version.clone(),
                git,
                ..EdgeQuery::default()
            };
            let check = refused(axis);
            let streamed: Vec<_> = storage.nodes(nodes.clone()).collect().await;
            assert_eq!(streamed.len(), 1, "one refusal, no rows");
            for row in streamed {
                check(row.expect_err("nodes refused"));
            }
            let ids: Vec<_> = storage.node_ids(nodes.clone()).collect().await;
            assert_eq!(ids.len(), 1, "one refusal, no ids");
            for id in ids {
                check(id.expect_err("node ids refused"));
            }
            let page = storage.nodes_page(nodes, limit, None).await;
            check(page.expect_err("node page refused"));
            let streamed: Vec<_> = storage.edges(edges.clone()).collect().await;
            assert_eq!(streamed.len(), 1, "one refusal, no rows");
            for row in streamed {
                check(row.expect_err("edges refused"));
            }
            let page = storage.edges_page(edges, limit, None).await;
            check(page.expect_err("edge page refused"));
        }
        // Without the axis fields the same read returns the rows.
        let plain = NodeQuery {
            scope: Some(scope.clone()),
            ..NodeQuery::default()
        };
        let rows: Vec<_> = storage.nodes(plain).collect().await;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(Result::is_ok));
    }

    #[tokio::test]
    async fn bulk_identity_reads_drain_deduplicate_and_keep_temporal_pins() {
        use futures::TryStreamExt;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut nodes = vec![make_node(&artifact, "root", at.value())];
        let mut edges = Vec::new();
        let mut ids = Vec::new();
        for index in 0..600 {
            let key = format!("item-{index}");
            let node = make_node(&artifact, &key, at.value());
            ids.push(node.core.id.clone());
            nodes.push(node);
            edges.push(edge_between(&artifact, &key, "root", at.value()));
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        storage.apply(changes).await.expect("fixture");
        let mut requested = ids.clone();
        requested.push(ids[0].clone());
        requested.push(NodeIdBuilder::new(&artifact).segment("absent").build());
        let before = storage.reader_payload_row_count();
        let rows: Vec<_> = storage
            .nodes_by_ids_at(&scope, &requested, at)
            .try_collect()
            .await
            .expect("bulk nodes");
        assert_eq!(rows.len(), 600);
        assert_eq!(storage.reader_payload_row_count() - before, 600);
        let actual: std::collections::BTreeSet<_> =
            rows.into_iter().map(|row| row.core.id).collect();
        assert_eq!(actual, ids.iter().cloned().collect());
        let root = NodeIdBuilder::new(&artifact).segment("root").build();
        let incoming: Vec<_> = storage
            .edges_by_ids_at(
                &scope,
                std::slice::from_ref(&root),
                true,
                &["imports".into()],
                at,
            )
            .try_collect()
            .await
            .expect("bulk incoming");
        assert_eq!(incoming.len(), 600);
        let outgoing: Vec<_> = storage
            .edges_by_ids_at(&scope, &requested, false, &[], at)
            .try_collect()
            .await
            .expect("bulk outgoing");
        assert_eq!(outgoing.len(), 600);
        let empty: Vec<_> = storage
            .nodes_by_ids_at(&scope, &[], at)
            .try_collect()
            .await
            .expect("empty");
        assert!(empty.is_empty());
        let later = Snapshot::committed(2).expect("later");
        let revised = make_node(&artifact, "item-0", later.value());
        storage
            .apply(make_changeset(scope.clone(), vec![revised]))
            .await
            .expect("revision");
        for (pin, expected) in [(at, at), (later, later)] {
            let rows: Vec<_> = storage
                .nodes_by_ids_at(&scope, std::slice::from_ref(&ids[0]), pin)
                .try_collect()
                .await
                .expect("history");
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].version.snapshot_start, expected);
        }
    }

    /// Rows one stream statement fetches, and so the most identities it may bind.
    const CHUNK: usize = STREAM_CHUNK_ROWS.get() as usize;

    // A literal, because every bound below reads CHUNK: raising the stream's chunk
    // size must fail here and never loosen them.
    const _: () = assert!(CHUNK <= 256);

    /// Every bulk read returns one row per identity here: the node itself, one
    /// `receipt_of` edge into it from a shared source and one edge out of it to
    /// a shared sink. Any lost or repeated row therefore shows in the identities.
    async fn seed_identities(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
        keys: &[String],
        at: Snapshot,
    ) -> (NodeId, Vec<NodeId>) {
        let mut source = make_node(artifact, "bulk-source", at.value());
        source.core.kind = "work.receipt".into();
        source.core.content = Some("{}".into());
        let source_id = source.core.id.clone();
        let mut nodes = vec![source, make_node(artifact, "bulk-sink", at.value())];
        let mut edges = Vec::new();
        let mut ids = Vec::new();
        for key in keys {
            let mut node = make_node(artifact, key, at.value());
            node.core.content = Some(r#"{"body":"payload"}"#.into());
            ids.push(node.core.id.clone());
            nodes.push(node);
            let mut into = edge_between(artifact, "bulk-source", key, at.value());
            into.relation_kind = Some("receipt_of".into());
            edges.push(into);
            edges.push(edge_between(artifact, key, "bulk-sink", at.value()));
        }
        let mut changes = make_changeset(Scope::Artifact(artifact.clone()), nodes);
        changes.edges = edges;
        apply(storage, changes).await;
        (source_id, ids)
    }

    /// `(longest JSON list, identities bound)` of one statement. A lone text
    /// parameter that is an identity is the resume key or a positional bind and
    /// counts once; a recipient list names no requested identity and counts none.
    fn bound_identities(
        params: &[Value],
        requested: &std::collections::BTreeSet<String>,
    ) -> (usize, usize) {
        let mut longest = 0;
        let mut total = 0;
        for param in params {
            let Value::Text(text) = param else { continue };
            if requested.contains(text) {
                total += 1;
            } else if let Ok(list) = serde_json::from_str::<Vec<String>>(text) {
                let members = list.iter().filter(|id| requested.contains(*id)).count();
                longest = longest.max(members);
                total += members;
            }
        }
        (longest, total)
    }

    /// Takes the recorder for the drain that just ended and holds each of its
    /// statements to one chunk. Returns `(statements, identities bound)`.
    fn take_statements_of_one_chunk(label: &str, requested: &[NodeId]) -> (usize, usize) {
        let issued = take_issued_params();
        assert!(!issued.is_empty(), "{label}: the drain issued no statement");
        let requested: std::collections::BTreeSet<String> =
            requested.iter().map(ToString::to_string).collect();
        let mut total = 0;
        for (index, params) in issued.iter().enumerate() {
            let (longest, bound) = bound_identities(params, &requested);
            assert!(
                longest <= CHUNK,
                "{label}: statement {index} binds a list of {longest} identities, above one chunk of {CHUNK}"
            );
            assert!(
                bound <= CHUNK + 1,
                "{label}: statement {index} binds {bound} identities, above one chunk plus its resume key"
            );
            total += bound;
        }
        (issued.len(), total)
    }

    /// The lower bound keeps a read that stopped binding identities at all from
    /// passing as cheap.
    fn assert_bounded_drain(label: &str, requested: &[NodeId], rows: usize) {
        let (statements, total) = take_statements_of_one_chunk(label, requested);
        assert!(
            total >= requested.len(),
            "{label}: only {total} identities bound for {} requested",
            requested.len()
        );
        assert!(
            total <= 2 * rows,
            "{label}: {total} identities bound across {statements} statements to return {rows} rows"
        );
    }

    /// For sparse input, where a run of absent identities can legitimately bind more
    /// than twice the rows it returns, so only the per-statement bound applies. Windows
    /// cut before deduplicating would cost statements for repeats, so repeated input is
    /// also held to the statements its distinct identities need.
    fn assert_drain_windows(label: &str, requested: &[NodeId]) {
        let (statements, _) = take_statements_of_one_chunk(label, requested);
        let distinct = requested
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        if distinct < requested.len() {
            let most = distinct / CHUNK + 2;
            assert!(
                statements <= most,
                "{label}: {statements} statements for {distinct} distinct identities, above {most}"
            );
        }
    }

    /// The reader's receipts, in a store that then reads as a settled projection.
    async fn publish_receipt_sources(
        storage: &SqliteStorage,
        scope: &Scope,
        sources: &[NodeId],
        at: Snapshot,
    ) {
        let routes: Vec<_> = sources
            .iter()
            .map(|source| hylla_storage::WorkReceiptRoute {
                node_id: source.clone(),
                snapshot_start: at,
                recipient: "reader".into(),
            })
            .collect();
        let generation = storage
            .work_receipt_projection_state(scope)
            .await
            .expect("receipt state")
            .generation;
        assert!(
            storage
                .publish_work_receipt_routes(scope, generation, &routes)
                .await
                .expect("publish receipt routes")
        );
    }

    /// Each item's stored payload as its validation payload, read as a settled projection.
    async fn publish_addressed_items(storage: &SqliteStorage, scope: &Scope, items: &[Node]) {
        let routes: Vec<_> = items
            .iter()
            .map(|item| hylla_storage::WorkAddressedRoute {
                node_id: item.core.id.clone(),
                snapshot_start: item.version.snapshot_start,
                validation_content: item.core.content.clone().expect("content"),
                recipients: vec!["reader".into()],
            })
            .collect();
        let generation = storage
            .work_addressed_projection_state(scope)
            .await
            .expect("addressed state")
            .generation;
        assert!(
            storage
                .publish_work_addressed_routes(scope, generation, &routes)
                .await
                .expect("publish addressed routes")
        );
    }

    /// Tests reuse a store across inputs, so each pass must clear what the last one
    /// published or its not-ready arm would really run ready.
    async fn clear_projection_readiness(storage: &SqliteStorage) {
        storage
            .conn
            .with_conn(|conn| {
                conn.execute_batch(
                    "UPDATE work_receipt_projection_state SET validated_generation=NULL;
                     UPDATE work_addressed_projection_state SET validated_generation=NULL;",
                )?;
                Ok(())
            })
            .await
            .expect("clear readiness");
    }

    #[tokio::test]
    async fn bulk_reads_bind_one_chunk_of_identities_per_statement() {
        use futures::TryStreamExt;

        const IDENTITIES: usize = 2_000;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let keys: Vec<_> = (0..IDENTITIES).map(|i| format!("k-{i:05}")).collect();
        let (source, ids) = seed_identities(&storage, &artifact, &keys, at).await;
        let reader = vec!["reader".to_owned()];

        // Only the drains below are under test, not whatever seeding read back.
        let _ = take_issued_params();
        let rows: Vec<_> = storage
            .nodes_by_ids_at(&scope, &ids, at)
            .try_collect()
            .await
            .expect("nodes");
        assert_eq!(rows.len(), IDENTITIES);
        assert_bounded_drain("nodes_by_ids_at", &ids, rows.len());

        let rows: Vec<_> = storage
            .work_validation_nodes_at(&scope, &ids, at)
            .try_collect()
            .await
            .expect("validation nodes");
        assert_eq!(rows.len(), IDENTITIES);
        assert_bounded_drain("work_validation_nodes_at", &ids, rows.len());

        for (label, incoming) in [
            ("edges_by_ids_at, incoming", true),
            ("edges_by_ids_at, outgoing", false),
        ] {
            let rows: Vec<_> = storage
                .edges_by_ids_at(&scope, &ids, incoming, &[], at)
                .try_collect()
                .await
                .expect("edges");
            assert_eq!(rows.len(), IDENTITIES);
            assert_bounded_drain(label, &ids, rows.len());
        }

        let rows: Vec<_> = storage
            .work_receipt_edges_at(&scope, &ids, &reader, at)
            .try_collect()
            .await
            .expect("receipt edges, projection not ready");
        assert_eq!(rows.len(), IDENTITIES);
        assert_bounded_drain("work_receipt_edges_at, not ready", &ids, rows.len());

        // Recipient selection runs with the projection ready, so this is the shape
        // that costs a write in production.
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("state")
            .generation;
        assert!(
            storage
                .publish_work_receipt_routes(
                    &scope,
                    generation,
                    &[hylla_storage::WorkReceiptRoute {
                        node_id: source,
                        snapshot_start: at,
                        recipient: "reader".into(),
                    }],
                )
                .await
                .expect("publish routes")
        );
        let rows: Vec<_> = storage
            .work_receipt_edges_at(&scope, &ids, &reader, at)
            .try_collect()
            .await
            .expect("receipt edges, projection ready");
        assert_eq!(rows.len(), IDENTITIES);
        assert_bounded_drain("work_receipt_edges_at, ready", &ids, rows.len());
    }

    /// SQLite compares TEXT under BINARY as raw UTF-8 bytes, so the oracle sorts
    /// bytes and never leans on `NodeId`'s own ordering.
    fn sql_order(ids: &[NodeId]) -> Vec<NodeId> {
        let mut ids = ids.to_vec();
        ids.sort_by(|a, b| a.as_str().as_bytes().cmp(b.as_str().as_bytes()));
        ids.dedup();
        ids
    }

    /// Every bulk read returns exactly `present`, once each, in SQL order, and each
    /// statement binds at most one chunk. The two reads that change once a projection
    /// is ready run both ways, since production selection runs ready and those reads
    /// then carry extra clauses and parameters.
    async fn assert_bulk_reads_return(
        storage: &SqliteStorage,
        scope: &Scope,
        at: Snapshot,
        requested: &[NodeId],
        present: &[NodeId],
        label: &str,
    ) {
        use futures::TryStreamExt;

        clear_projection_readiness(storage).await;
        let expected = sql_order(present);
        let _ = take_issued_params();
        let stored: Vec<_> = storage
            .nodes_by_ids_at(scope, requested, at)
            .try_collect()
            .await
            .expect("nodes");
        assert_drain_windows(&format!("{label}: nodes_by_ids_at"), requested);
        let actual: Vec<_> = stored.iter().map(|row| row.core.id.clone()).collect();
        assert_eq!(actual, expected, "{label}: nodes_by_ids_at");
        let _ = take_issued_params();
        let nodes: Vec<_> = storage
            .work_validation_nodes_at(scope, requested, at)
            .try_collect()
            .await
            .expect("validation nodes");
        assert_drain_windows(&format!("{label}: work_validation_nodes_at"), requested);
        let actual: Vec<_> = nodes.into_iter().map(|row| row.core.id).collect();
        assert_eq!(actual, expected, "{label}: work_validation_nodes_at");
        let _ = take_issued_params();
        let edges: Vec<_> = storage
            .edges_by_ids_at(scope, requested, true, &["receipt_of".into()], at)
            .try_collect()
            .await
            .expect("incoming");
        assert_drain_windows(&format!("{label}: incoming edges_by_ids_at"), requested);
        let actual: Vec<_> = edges.into_iter().map(|edge| edge.to).collect();
        assert_eq!(actual, expected, "{label}: incoming edges_by_ids_at");
        let _ = take_issued_params();
        let edges: Vec<_> = storage
            .edges_by_ids_at(scope, requested, false, &[], at)
            .try_collect()
            .await
            .expect("outgoing");
        assert_drain_windows(&format!("{label}: outgoing edges_by_ids_at"), requested);
        let actual: Vec<_> = edges.into_iter().map(|edge| edge.from).collect();
        assert_eq!(actual, expected, "{label}: outgoing edges_by_ids_at");
        let _ = take_issued_params();
        let edges: Vec<_> = storage
            .work_receipt_edges_at(scope, requested, &["reader".into()], at)
            .try_collect()
            .await
            .expect("receipts");
        assert_drain_windows(&format!("{label}: work_receipt_edges_at"), requested);
        let sources: std::collections::BTreeSet<_> =
            edges.iter().map(|edge| edge.from.clone()).collect();
        let actual: Vec<_> = edges.into_iter().map(|edge| edge.to).collect();
        assert_eq!(actual, expected, "{label}: work_receipt_edges_at");

        let sources: Vec<_> = sources.into_iter().collect();
        publish_receipt_sources(storage, scope, &sources, at).await;
        publish_addressed_items(storage, scope, &stored).await;
        let _ = take_issued_params();
        let nodes: Vec<_> = storage
            .work_validation_nodes_at(scope, requested, at)
            .try_collect()
            .await
            .expect("validation nodes, ready");
        assert_drain_windows(
            &format!("{label}: work_validation_nodes_at, ready"),
            requested,
        );
        let actual: Vec<_> = nodes.into_iter().map(|row| row.core.id).collect();
        assert_eq!(actual, expected, "{label}: work_validation_nodes_at, ready");
        let _ = take_issued_params();
        let edges: Vec<_> = storage
            .work_receipt_edges_at(scope, requested, &["reader".into()], at)
            .try_collect()
            .await
            .expect("receipts, ready");
        assert_drain_windows(&format!("{label}: work_receipt_edges_at, ready"), requested);
        let actual: Vec<_> = edges.into_iter().map(|edge| edge.to).collect();
        assert_eq!(actual, expected, "{label}: work_receipt_edges_at, ready");
    }

    async fn window_store(keys: &[String]) -> (SqliteStorage, ArtifactRef, Vec<NodeId>) {
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let at = Snapshot::committed(1).expect("pin");
        let (_, ids) = seed_identities(&storage, &artifact, keys, at).await;
        (storage, artifact, ids)
    }

    /// A window whose every identity is absent returns zero rows, the same thing
    /// a finished read returns; stopping there would lose every row after it.
    #[tokio::test]
    async fn bulk_reads_cross_runs_of_absent_identities() {
        let present_keys = vec!["b-present".to_owned(), "m-present".to_owned()];
        let (storage, artifact, ids) = window_store(&present_keys).await;
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let absent = |prefix: &str, count: usize| -> Vec<NodeId> {
            (0..count)
                .map(|i| {
                    NodeIdBuilder::new(&artifact)
                        .segment(format!("{prefix}-absent-{i:04}"))
                        .build()
                })
                .collect()
        };
        let m_present = std::slice::from_ref(&ids[1]);
        for (label, run, kept) in [
            ("long run before", absent("a", 600), m_present),
            ("exactly one chunk before", absent("a", CHUNK), m_present),
            (
                "one more than a chunk before",
                absent("a", CHUNK + 1),
                m_present,
            ),
            ("run between", absent("c", 600), &ids[..]),
            ("run after", absent("z", 600), &ids[..]),
        ] {
            let mut requested = run;
            requested.extend_from_slice(kept);
            assert_bulk_reads_return(&storage, &scope, at, &requested, kept, label).await;
        }
        assert_bulk_reads_return(&storage, &scope, at, &absent("a", 600), &[], "only absent").await;
    }

    /// One identity's rows can outnumber a chunk wherever it sits in a window, so
    /// a read that moves on when a statement fills up would lose the rest of them.
    /// A node read at a pin has one row per identity, so only edges carry this case.
    #[tokio::test]
    async fn bulk_edge_reads_keep_an_identity_with_more_rows_than_a_chunk() {
        use futures::TryStreamExt;

        const NEIGHBOURS: usize = 2 * CHUNK + 88;
        let at = Snapshot::committed(1).expect("pin");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let in_order = |pairs: &mut Vec<(NodeId, NodeId)>| {
            pairs.sort_by(|a, b| {
                (a.0.as_str().as_bytes(), a.1.as_str().as_bytes())
                    .cmp(&(b.0.as_str().as_bytes(), b.1.as_str().as_bytes()))
            });
        };
        for position in [0, CHUNK - 1, CHUNK, CHUNK + 43] {
            let storage = work_store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let mut nodes = Vec::new();
            let mut sources = Vec::new();
            for j in 0..NEIGHBOURS {
                let mut source = make_node(&artifact, &format!("s-{j:04}"), at.value());
                source.core.kind = "work.receipt".into();
                source.core.content = Some("{}".into());
                sources.push(source.core.id.clone());
                nodes.push(source);
                nodes.push(make_node(&artifact, &format!("t-{j:04}"), at.value()));
            }
            let mut edges = Vec::new();
            let mut requested = Vec::new();
            let mut into = Vec::new();
            let mut out_of = Vec::new();
            for i in 0..(CHUNK + 44) {
                let key = format!("k-{i:04}");
                let node = make_node(&artifact, &key, at.value());
                requested.push(node.core.id.clone());
                nodes.push(node);
                let neighbours = if i == position { NEIGHBOURS } else { 1 };
                for j in 0..neighbours {
                    let mut edge = edge_between(&artifact, &format!("s-{j:04}"), &key, at.value());
                    edge.relation_kind = Some("receipt_of".into());
                    into.push((edge.to.clone(), edge.from.clone()));
                    edges.push(edge);
                    let edge = edge_between(&artifact, &key, &format!("t-{j:04}"), at.value());
                    out_of.push((edge.from.clone(), edge.to.clone()));
                    edges.push(edge);
                }
            }
            in_order(&mut into);
            in_order(&mut out_of);
            let mut changes = make_changeset(scope.clone(), nodes);
            changes.edges = edges;
            apply(&storage, changes).await;

            let _ = take_issued_params();
            let found: Vec<_> = storage
                .edges_by_ids_at(&scope, &requested, true, &["receipt_of".into()], at)
                .try_collect()
                .await
                .expect("incoming");
            assert_drain_windows(&format!("incoming, hub at {position}"), &requested);
            let actual: Vec<_> = found.into_iter().map(|e| (e.to, e.from)).collect();
            assert_eq!(actual, into, "incoming, hub at {position}");
            let _ = take_issued_params();
            let found: Vec<_> = storage
                .work_receipt_edges_at(&scope, &requested, &["reader".into()], at)
                .try_collect()
                .await
                .expect("receipts");
            assert_drain_windows(&format!("receipts, hub at {position}"), &requested);
            let actual: Vec<_> = found.into_iter().map(|e| (e.to, e.from)).collect();
            assert_eq!(actual, into, "receipts, hub at {position}");
            let _ = take_issued_params();
            let found: Vec<_> = storage
                .edges_by_ids_at(&scope, &requested, false, &[], at)
                .try_collect()
                .await
                .expect("outgoing");
            assert_drain_windows(&format!("outgoing, hub at {position}"), &requested);
            let actual: Vec<_> = found.into_iter().map(|e| (e.from, e.to)).collect();
            assert_eq!(actual, out_of, "outgoing, hub at {position}");

            publish_receipt_sources(&storage, &scope, &sources, at).await;
            let _ = take_issued_params();
            let found: Vec<_> = storage
                .work_receipt_edges_at(&scope, &requested, &["reader".into()], at)
                .try_collect()
                .await
                .expect("receipts, ready");
            assert_drain_windows(&format!("receipts ready, hub at {position}"), &requested);
            let actual: Vec<_> = found.into_iter().map(|e| (e.to, e.from)).collect();
            assert_eq!(actual, into, "receipts ready, hub at {position}");
        }
    }

    /// An identity's outgoing edges stream by target, whatever order they were
    /// written in, and a kind filter keeps that order: the first edge of a kind
    /// in a read of every kind is the first a read of that kind alone streams.
    #[tokio::test]
    async fn bulk_outgoing_edges_stream_by_target_with_or_without_a_kind_filter() {
        use futures::TryStreamExt;

        let at = Snapshot::committed(1).expect("pin");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = work_store().await;
        let id = |key: &str| NodeIdBuilder::new(&artifact).segment(key).build();
        let mut nodes = vec![make_node(&artifact, "request", at.value())];
        let mut edges = Vec::new();
        for (target, kind) in [
            ("t-c", "on"),
            ("t-a", "receipt_of"),
            ("t-d", "on"),
            ("t-b", "on"),
        ] {
            nodes.push(make_node(&artifact, target, at.value()));
            let mut edge = edge_between(&artifact, "request", target, at.value());
            edge.relation_kind = Some(kind.into());
            edges.push(edge);
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        apply(&storage, changes).await;
        let request = id("request");
        for (label, kinds, expected) in [
            ("every kind", Vec::new(), vec!["t-a", "t-b", "t-c", "t-d"]),
            ("one kind", vec!["on".to_owned()], vec!["t-b", "t-c", "t-d"]),
        ] {
            let found: Vec<_> = storage
                .edges_by_ids_at(&scope, std::slice::from_ref(&request), false, &kinds, at)
                .try_collect()
                .await
                .expect(label);
            let actual: Vec<_> = found.into_iter().map(|edge| edge.to).collect();
            let expected: Vec<_> = expected.into_iter().map(id).collect();
            assert_eq!(actual, expected, "{label}");
        }
    }

    /// Windows cut by position would repeat an identity that appears twice and
    /// return rows out of order for a list the caller did not sort.
    #[tokio::test]
    async fn bulk_reads_accept_unsorted_and_duplicate_identities() {
        const COUNT: usize = 600;
        let keys: Vec<_> = (0..COUNT).map(|i| format!("u-{i:04}")).collect();
        let (storage, artifact, ids) = window_store(&keys).await;
        let scope = Scope::Artifact(artifact);
        let at = Snapshot::committed(1).expect("pin");
        let reversed: Vec<_> = ids.iter().rev().cloned().collect();
        // 389 is coprime with COUNT, so this visits every identity once, scattered.
        let scattered: Vec<_> = (0..COUNT).map(|i| ids[(i * 389) % COUNT].clone()).collect();
        let mut repeated = vec![ids[COUNT - 1].clone(); COUNT];
        repeated.extend(ids.iter().cloned());
        repeated.extend(vec![ids[0].clone(); COUNT]);
        let doubled: Vec<_> = ids.iter().chain(ids.iter()).cloned().collect();
        for (label, requested) in [
            ("reversed", reversed),
            ("scattered", scattered),
            ("long duplicate runs at both ends", repeated),
            ("every identity twice", doubled),
        ] {
            assert_bulk_reads_return(&storage, &scope, at, &requested, &ids, label).await;
        }
    }

    /// A drain takes the connection per statement, so a writer can commit between two
    /// of its windows, and only the pin keeps the later windows at the state the first
    /// one read. The write touches identities the stream has yielded, holds buffered,
    /// resumes on and has yet to reach, and adds one that did not exist at the pin.
    ///
    /// A row's window end stays out of the comparison: a row decoded before the write
    /// reads open and one decoded after reads closed, and both are the row at the pin.
    #[tokio::test]
    async fn pinned_bulk_drain_ignores_a_write_between_its_windows() {
        const IDENTITIES: usize = 2 * CHUNK + 88;
        let keys: Vec<_> = (0..IDENTITIES).map(|i| format!("w-{i:05}")).collect();
        let (storage, artifact, ids) = window_store(&keys).await;
        assert_eq!(
            sql_order(&ids),
            ids,
            "positions below must be positions in the drain"
        );
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let later = Snapshot::committed(2).expect("later");

        let mut write = Vec::new();
        for position in [0, 100, CHUNK - 1, CHUNK + 44, 2 * CHUNK + 44] {
            let mut revised = make_node(&artifact, &keys[position], later.value());
            revised.core.content = Some(r#"{"body":"revised"}"#.into());
            write.push(revised);
        }
        let mut born = make_node(
            &artifact,
            &format!("{}-born", keys[CHUNK + 44]),
            later.value(),
        );
        born.core.content = Some(r#"{"body":"revised"}"#.into());
        let mut requested = ids.clone();
        requested.push(born.core.id.clone());
        write.push(born);
        let written: Vec<_> = write.iter().map(|node| node.core.id.clone()).collect();

        // The recorder also holds what seeding read back, which is not this drain's.
        let _ = take_issued_params();
        let mut stream = storage.nodes_by_ids_at(&scope, &requested, at);
        let first = stream.next().await.expect("first row").expect("decode");
        assert_eq!(
            take_issued_params().len(),
            1,
            "the write must land after the first statement and before the second"
        );

        apply(&storage, make_changeset(scope.clone(), write)).await;

        // Holds only the drain's own statements from here on.
        let _ = take_issued_params();
        let rest = drain(stream).await;
        assert!(
            take_issued_params().len() >= 2,
            "the drain must cross more than one window after the write"
        );
        let seen: Vec<_> = std::iter::once(first)
            .chain(rest)
            .map(|node| (node.core.id, node.version.snapshot_start, node.core.content))
            .collect();
        let expected: Vec<_> = ids
            .iter()
            .map(|id| (id.clone(), at, Some(r#"{"body":"payload"}"#.to_owned())))
            .collect();
        assert_eq!(seen, expected);

        // A write that never landed would pass everything above.
        let moved: Vec<_> = drain(storage.nodes_by_ids_at(&scope, &requested, later))
            .await
            .into_iter()
            .filter(|node| node.version.snapshot_start == later)
            .map(|node| node.core.id)
            .collect();
        assert_eq!(moved, sql_order(&written));
    }

    #[tokio::test]
    async fn bulk_reads_are_exact_at_chunk_boundaries() {
        for count in [CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 1] {
            let keys: Vec<_> = (0..count).map(|i| format!("b-{i:04}")).collect();
            let (storage, artifact, ids) = window_store(&keys).await;
            let scope = Scope::Artifact(artifact);
            let at = Snapshot::committed(1).expect("pin");
            let label = format!("{count} identities");
            assert_bulk_reads_return(&storage, &scope, at, &ids, &ids, &label).await;
        }
    }

    /// Windows compare identities as they do in Rust and bind them through JSON,
    /// while SQLite compares UTF-8 bytes. Escapes, quotes and characters whose
    /// byte order differs from their UTF-16 order must survive all three, and
    /// classes cross window boundaries at some positions, where a wrong order shows.
    #[tokio::test]
    async fn bulk_reads_keep_escaped_and_non_ascii_identities_in_sql_order() {
        let mut keys = Vec::new();
        for class in [
            "%",
            "%2F-",
            "%2f-",
            "a%b-",
            "a/b-",
            "Z-",
            "~-",
            "é-",
            "日本語-",
            "\u{FFFD}-",
            "🦀-",
            "\"quote-",
            "back\\slash-",
        ] {
            keys.extend((0..150).map(|i| format!("{class}{i:04}")));
        }
        let (storage, artifact, ids) = window_store(&keys).await;
        let scope = Scope::Artifact(artifact);
        let at = Snapshot::committed(1).expect("pin");
        assert_bulk_reads_return(&storage, &scope, at, &ids, &ids, "input order").await;
        let reversed: Vec<_> = ids.iter().rev().cloned().collect();
        assert_bulk_reads_return(&storage, &scope, at, &reversed, &ids, "reversed").await;
    }

    #[tokio::test]
    async fn schema_off_addressed_ids_preserve_malformed_json() {
        use futures::TryStreamExt;

        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut nodes = Vec::new();
        let mut expected = Vec::new();
        for (key, content, selected) in [
            (
                "addressed",
                r#"{"author":"writer","to":["reader"],"body":"valid"}"#,
                true,
            ),
            (
                "other",
                r#"{"author":"writer","to":["other"],"body":"valid"}"#,
                false,
            ),
            ("broken-object", "{", true),
            ("broken-text", "not a payload", true),
        ] {
            let mut node = make_node(&artifact, key, at.value());
            node.core.kind = "work.comment".into();
            node.core.content = Some(content.into());
            if selected {
                expected.push(node.core.id.clone());
            }
            nodes.push(node);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("fixture");
        assert!(
            !storage
                .work_projection_schema
                .load(std::sync::atomic::Ordering::Acquire)
        );
        let mut actual: Vec<_> = storage
            .work_addressed_ids(scope, at, vec!["reader".into()])
            .try_collect()
            .await
            .expect("schema-off routing preserves invalid JSON for Work decoding");
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
    }

    #[tokio::test]
    async fn schema_off_validation_nodes_preserve_malformed_json() {
        use futures::TryStreamExt;

        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut nodes = Vec::new();
        let mut expected = std::collections::BTreeMap::new();
        for (key, content, projected) in [
            (
                "valid",
                r#"{"author":"writer","to":["reader"],"body":"large body"}"#,
                r#"{"author":"writer","to":["reader"],"body":""}"#,
            ),
            ("broken-object", "{", "{"),
            ("broken-text", "not a payload", "not a payload"),
        ] {
            let mut node = make_node(&artifact, key, at.value());
            node.core.kind = "work.comment".into();
            node.core.content = Some(content.into());
            expected.insert(node.core.id.clone(), Some(projected.to_owned()));
            nodes.push(node);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("fixture");
        assert!(
            !storage
                .work_projection_schema
                .load(std::sync::atomic::Ordering::Acquire)
        );
        let ids: Vec<_> = expected.keys().cloned().collect();
        let actual: Vec<_> = storage
            .work_validation_nodes_at(&scope, &ids, at)
            .try_collect()
            .await
            .expect("schema-off validation preserves invalid JSON for Work decoding");
        assert_eq!(actual.len(), expected.len());
        let actual: std::collections::BTreeMap<_, _> = actual
            .into_iter()
            .map(|node| (node.core.id, node.core.content))
            .collect();
        assert_eq!(actual, expected);
    }

    #[tokio::test]
    async fn compact_validation_reads_preserve_metadata_and_bound_returned_bytes() {
        use futures::TryStreamExt;
        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut node = make_node(&artifact, "compact", at.value());
        node.core.kind = "work.comment".into();
        let payload = serde_json::json!({
            "author":"reader", "to":["reader"], "body":"x".repeat(1_000_000),
            "title":"retained", "change":{"action":"recipients","added":["reader"]}
        });
        node.core.content = Some(payload.to_string());
        let id = node.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("fixture");
        let compact: Vec<_> = storage
            .work_validation_nodes_at(&scope, std::slice::from_ref(&id), at)
            .try_collect()
            .await
            .expect("compact");
        assert_eq!(compact.len(), 1);
        let text = compact[0].core.content.as_deref().expect("content");
        assert!(text.len() < 1024, "compact bytes: {}", text.len());
        let mut expected = payload;
        expected["body"] = serde_json::json!("");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(text).expect("json"),
            expected
        );
        let full = storage
            .get_node_at(&scope, &id, at)
            .await
            .expect("original");
        assert!(full.core.content.as_deref().expect("full content").len() > 1_000_000);
    }

    #[tokio::test]
    async fn compact_work_payload_preserves_malformed_fields_and_duplicates() {
        let storage = store().await;
        storage.conn.with_read(|conn| {
            for raw in [
                r#"{"body":"large","title":"large","author":"a","author":"b"}"#,
                r#"{"body":"one","body":"two","title":"one","title":"two"}"#,
                r#"{"body":null,"title":42}"#,
                r#"{"body":42,"title":null}"#,
                r#"{"author":"reader"}"#,
            ] {
                let projected: String = conn.query_row(
                    "SELECT CASE WHEN json_type(?1, '$.body') = 'text' THEN json_set(?1, '$.body', '') ELSE ?1 END",
                    [raw], |row| row.get(0),
                )?;
                let before: Vec<(String, String)> = conn.prepare("SELECT key, type FROM json_each(?)")?
                    .query_map([raw], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                let after: Vec<(String, String)> = conn.prepare("SELECT key, type FROM json_each(?)")?
                    .query_map([projected], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<_, _>>()?;
                assert_eq!(before, after, "projection must retain duplicate and malformed fields");
            }
            Ok(())
        }).await.expect("projection parity");
    }

    #[tokio::test]
    async fn card_facts_profile_body_size_with_exact_membership() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        for body in ["short".to_owned(), "board fixture content ".repeat(4800)] {
            let storage = work_store().await;
            let mut expected = Vec::new();
            let mut nodes = Vec::new();
            for index in 0..2400 {
                let mut node =
                    make_node(&artifact, &format!("fact-profile-{index:05}"), at.value());
                node.core.kind = "work.card".into();
                node.core.content=Some(serde_json::json!({"body":body,"column":"todo","archived":false,"pinned":false}).to_string());
                expected.push(node.core.id.clone());
                nodes.push(node);
            }
            apply(&storage, make_changeset(scope.clone(), nodes)).await;
            let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
                Layout::NullOpen,
                &scope,
                at,
                false,
                false,
                CardFactsDriver::OneColumn,
            );
            params.push(Value::Text("todo".to_owned()));
            storage
                .conn
                .with_read(move |conn| {
                    let plan = conn
                        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    let started = std::time::Instant::now();
                    let mut statement = conn.prepare(&sql)?;
                    let mut actual = statement
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(0)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    // The statement holds no sort; the caller orders what it read.
                    actual.sort();
                    assert_eq!(
                        actual,
                        expected.iter().map(ToString::to_string).collect::<Vec<_>>()
                    );
                    eprintln!(
                        "card facts profile body_bytes={} elapsed_ms={} vm_steps={} plan={plan:?}",
                        body.len(),
                        started.elapsed().as_millis(),
                        statement.get_status(rusqlite::StatementStatus::VmStep)
                    );
                    Ok(())
                })
                .await
                .expect("facts profile");
        }
    }

    #[tokio::test]
    async fn addressed_query_profiles_large_bodies_with_exact_membership() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        for body in ["short".to_owned(), "board fixture content ".repeat(4_800)] {
            let storage = work_store().await;
            let mut nodes = Vec::new();
            let mut expected = Vec::new();
            for index in 0..4_800 {
                let mut node = make_node(
                    &artifact,
                    &format!("addressed-profile-{index:05}"),
                    at.value(),
                );
                node.core.kind = if index % 2 == 0 {
                    "work.card"
                } else {
                    "work.comment"
                }
                .into();
                let recipient = if index < 600 && index % 2 == 1 {
                    "reader"
                } else {
                    "other"
                };
                node.core.content = Some(
                    serde_json::json!({"author":"developer", "body":body, "to":[recipient]})
                        .to_string(),
                );
                if recipient == "reader" {
                    expected.push(node.core.id.clone());
                }
                nodes.push(node);
            }
            apply(&storage, make_changeset(scope.clone(), nodes)).await;
            let read = SqliteStorage::work_addressed_read(
                Layout::NullOpen,
                scope.clone(),
                at,
                vec!["reader".into()],
            );
            storage.conn.with_read(move |conn| {
            let (sql, params) = read.chunk_sql(None, 256)?;
            let plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?.query_map(rusqlite::params_from_iter(params.iter()), |row| row.get::<_, String>(3))?.collect::<Result<Vec<_>, _>>()?;
            let started = std::time::Instant::now();
            let mut after = None;
            let mut actual = Vec::new();
            let mut steps = 0;
            loop {
                let (sql, params) = read.chunk_sql(after.as_deref(), 256)?;
                let mut statement = conn.prepare(&sql)?;
                let chunk = statement.query_map(rusqlite::params_from_iter(params.iter()), |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                if let Some(last) = chunk.last() { after = Some(vec![Value::Text(last.clone())]); }
                let done = chunk.len() < 256;
                actual.extend(chunk);
                if done { break; }
            }
            let elapsed = started.elapsed();
            assert_eq!(actual, expected.iter().map(ToString::to_string).collect::<Vec<_>>());
            eprintln!("addressed profile rows=4800 body_bytes={} selected={} elapsed_ms={} vm_steps={steps} plan={plan:?}", body.len(), actual.len(), elapsed.as_millis());
            Ok(())
        }).await.expect("profile production query");
        }
    }

    #[tokio::test]
    async fn addressed_ids_keep_alias_and_provenance_without_payload_mapping() {
        use futures::TryStreamExt;

        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("snapshot");
        let mut expected = Vec::new();
        let mut nodes = Vec::new();
        for (key, content, included) in [
            ("addressed", serde_json::json!({"to": ["old-name"]}), true),
            (
                "provenance",
                serde_json::json!({"to": [], "change": {"action": "recipients", "added": ["new-name"]}}),
                true,
            ),
            ("other", serde_json::json!({"to": ["someone-else"]}), false),
            ("self", serde_json::json!({"to": ["new-name"]}), true),
            (
                "self-provenance",
                serde_json::json!({"to": [], "change": {"action": "recipients", "added": ["new-name"]}}),
                true,
            ),
        ] {
            let mut node = make_node(&artifact, key, at.value());
            node.core.kind = "work.comment".into();
            let mut content = content;
            content["author"] = serde_json::json!(if key.starts_with("self") {
                "old-name"
            } else {
                "developer"
            });
            node.core.content = Some(content.to_string());
            if included {
                expected.push(node.core.id.clone());
            }
            nodes.push(node);
        }
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("fixture");
        let mut excluded_kind = make_node(&artifact, "addressed-receipt", at.value());
        excluded_kind.core.kind = "work.receipt".into();
        excluded_kind.core.content =
            Some(serde_json::json!({"author": "developer", "to": ["old-name"]}).to_string());
        apply(&storage, make_changeset(scope.clone(), vec![excluded_kind])).await;
        let mut foreign = artifact.clone();
        foreign.branch = "addressed-foreign".into();
        let mut foreign_node = make_node(&foreign, "addressed-foreign", at.value());
        foreign_node.core.kind = "work.comment".into();
        foreign_node.core.content =
            Some(serde_json::json!({"author": "developer", "to": ["old-name"]}).to_string());
        apply(
            &storage,
            make_changeset(Scope::Artifact(foreign), vec![foreign_node]),
        )
        .await;
        expected.sort();
        let before = storage.reader_payload_row_count();
        let mut actual: Vec<NodeId> = storage
            .work_addressed_ids(
                scope.clone(),
                at,
                vec!["new-name".into(), "old-name".into()],
            )
            .try_collect()
            .await
            .expect("projection");
        actual.sort();
        assert_eq!(actual, expected);
        assert_eq!(storage.reader_payload_row_count(), before);
        let later = Snapshot::committed(2).expect("later snapshot");
        let mut revised = make_node(&artifact, "addressed", later.value());
        revised.core.kind = "work.comment".into();
        revised.core.content =
            Some(serde_json::json!({"author": "developer", "to": ["someone-else"]}).to_string());
        storage
            .apply(make_changeset(scope.clone(), vec![revised]))
            .await
            .expect("recipient change");
        let old: Vec<NodeId> = storage
            .work_addressed_ids(scope.clone(), at, vec!["old-name".into()])
            .try_collect()
            .await
            .expect("old recipients");
        let current: Vec<NodeId> = storage
            .work_addressed_ids(scope, later, vec!["old-name".into()])
            .try_collect()
            .await
            .expect("current recipients");
        assert_eq!(old.len(), 1);
        assert!(current.is_empty());
    }

    #[tokio::test]
    async fn validated_addressed_routes_do_not_reuse_earlier_recipients() {
        use futures::TryStreamExt;
        use hylla_storage::WorkAddressedRoute;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut routes = Vec::new();
        let mut id = None;
        for (version, recipient) in [(1, "earlier"), (2, "later")] {
            let pin = Snapshot::committed(version).expect("pin");
            let mut node = make_node(&artifact, "recipient-revision", pin.value());
            node.core.kind = "work.comment".into();
            let content = serde_json::json!({"author":"writer","to":[recipient]}).to_string();
            node.core.content = Some(content.clone());
            id = Some(node.core.id.clone());
            routes.push(WorkAddressedRoute {
                node_id: node.core.id.clone(),
                snapshot_start: pin,
                validation_content: content,
                recipients: vec![recipient.into()],
            });
            apply(&storage, make_changeset(scope.clone(), vec![node])).await;
        }
        let state = storage
            .work_addressed_projection_state(&scope)
            .await
            .expect("state");
        assert!(
            storage
                .publish_work_addressed_routes(&scope, state.generation, &routes)
                .await
                .expect("publish")
        );
        for (version, recipient, included) in [
            (1, "earlier", true),
            (1, "later", false),
            (2, "earlier", false),
            (2, "later", true),
        ] {
            let actual: Vec<NodeId> = storage
                .work_addressed_ids(
                    scope.clone(),
                    Snapshot::committed(version).expect("pin"),
                    vec![recipient.into()],
                )
                .try_collect()
                .await
                .expect("routes");
            assert_eq!(
                actual,
                if included {
                    vec![id.clone().expect("id")]
                } else {
                    vec![]
                },
                "version {version}, recipient {recipient}"
            );
        }
    }

    #[tokio::test]
    async fn card_facts_ignore_stale_metadata_until_projection_is_ready() {
        use hylla_storage::WorkAddressedRoute;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let pin = Snapshot::committed(1).expect("pin");
        let mut node = make_node(&artifact, "stale-card-facts", pin.value());
        node.core.kind = "work.card".into();
        node.core.content = Some(serde_json::json!({"column":"actual","pinned":false}).to_string());
        apply(&storage, make_changeset(scope.clone(), vec![node.clone()])).await;
        let state = storage
            .work_addressed_projection_state(&scope)
            .await
            .expect("state");
        assert!(
            storage
                .publish_work_addressed_routes(
                    &scope,
                    state.generation,
                    &[WorkAddressedRoute {
                        node_id: node.core.id.clone(),
                        snapshot_start: pin,
                        validation_content: serde_json::json!({"column":"stale","pinned":true})
                            .to_string(),
                        recipients: vec![],
                    }]
                )
                .await
                .expect("publish stale fixture")
        );
        // A ready projection is the row the read trusts, so one that says another
        // column is refused, naming the row.
        let ready = every_card(&storage, &scope, pin).await;
        assert!(
            matches!(&ready, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == node.core.id),
            "{ready:?}"
        );
        storage
            .conn
            .execute_batch("UPDATE work_addressed_projection_state SET validated_generation=NULL;")
            .await
            .expect("invalidate projection");
        let fallback = every_card(&storage, &scope, pin)
            .await
            .expect("fallback facts");
        assert_eq!(fallback[0].column.as_deref(), Some("actual"));
        assert!(!fallback[0].pinned);
    }

    /// Comparing a window against a key that is not text would pick a wrong
    /// window with no error, and rows would go missing.
    #[test]
    fn bulk_cursor_refuses_a_resume_key_that_is_not_text() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("target").build();
        let read = bulk_edge_keyset_read(
            Layout::NullOpen,
            &Scope::Artifact(artifact),
            &[id],
            true,
            &[],
            Snapshot::committed(1).expect("pin"),
        );
        assert!(matches!(
            read.chunk_sql(Some(&[Value::Integer(1)]), 8),
            Err(SqliteError::CorruptRow(_))
        ));
    }

    /// SQLite reads a negative `LIMIT` as no limit, so a negative chunk would have no
    /// bound on its rows and no meaningful window of identities to bind.
    #[test]
    fn bulk_chunk_refuses_a_negative_limit() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("target").build();
        let read = bulk_edge_keyset_read(
            Layout::NullOpen,
            &Scope::Artifact(artifact),
            &[id],
            true,
            &[],
            Snapshot::committed(1).expect("pin"),
        );
        assert!(
            read.chunk_sql(None, 1).is_ok(),
            "the read itself must be sound, so only the limit is refused"
        );
        assert!(
            read.chunk_sql(Some(&[Value::Text("target".into())]), 1)
                .is_ok(),
            "a text cursor must be sound too, so only the limit is refused"
        );
        assert!(matches!(
            read.chunk_sql(None, -1),
            Err(SqliteError::CorruptRow(_))
        ));
        assert!(matches!(
            read.chunk_sql(Some(&[Value::Text("target".into())]), -1),
            Err(SqliteError::CorruptRow(_))
        ));
    }

    #[tokio::test]
    async fn compact_bulk_reads_keep_scope_pin_and_edge_kind() {
        use futures::TryStreamExt;

        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let later = Snapshot::committed(2).expect("later");
        let mut foreign = artifact.clone();
        foreign.branch = "compact-foreign".into();
        let foreign_scope = Scope::Artifact(foreign.clone());
        let foreign_node = make_node(&foreign, "foreign", at.value());
        let foreign_id = foreign_node.core.id.clone();
        apply(
            &storage,
            make_changeset(foreign_scope.clone(), vec![foreign_node]),
        )
        .await;
        let mut local = make_node(&artifact, "local", at.value());
        local.core.content = Some(serde_json::json!({"body": "old"}).to_string());
        let local_id = local.core.id.clone();
        apply(&storage, make_changeset(scope.clone(), vec![local])).await;
        let mut revised = make_node(&artifact, "local", later.value());
        revised.core.content = Some(serde_json::json!({"body": "new"}).to_string());
        apply(&storage, make_changeset(scope.clone(), vec![revised])).await;
        let ids = vec![local_id.clone(), foreign_id];
        let full: Vec<_> = storage
            .nodes_by_ids_at(&scope, &ids, at)
            .try_collect()
            .await
            .expect("full nodes");
        let compact: Vec<_> = storage
            .work_validation_nodes_at(&scope, &ids, at)
            .try_collect()
            .await
            .expect("validation nodes");
        assert_eq!(full.len(), 1);
        assert_eq!(compact.len(), 1);
        assert_eq!(full[0].core.id, local_id);
        assert_eq!(compact[0].core.id, local_id);
        assert_eq!(compact[0].version.snapshot_start, at);
        assert_eq!(full[0].version.snapshot_start, at);

        let mut sources = Vec::new();
        let mut edges = Vec::new();
        for key in ["scope-receipt", "pin-receipt"] {
            let mut node = make_node(&artifact, key, at.value());
            node.core.kind = "work.receipt".into();
            node.core.content = Some("{}".into());
            sources.push(node);
            let mut edge = edge_between(&artifact, key, "local", at.value());
            edge.relation_kind = Some("receipt_of".into());
            edges.push(edge);
        }
        let mut unrelated = edge_between(&artifact, "scope-receipt", "local", at.value());
        unrelated.relation_kind = Some("on".into());
        edges.push(unrelated);
        let foreign_id = make_node(&foreign, "scope-receipt", at.value()).core.id;
        sources[0].core.id = foreign_id.clone();
        sources[0].core.scope = foreign_scope.clone();
        edges[0].from = foreign_id.clone();
        edges[2].from = foreign_id;
        let mut changes = make_changeset(scope.clone(), vec![sources[1].clone()]);
        changes.edges = edges;
        apply(&storage, changes).await;
        let foreign_owner =
            serde_json::json!({"author": "someone-else", "receipt": {"to": "someone-else"}})
                .to_string();
        let mut foreign_receipt = sources[0].clone();
        foreign_receipt.core.scope = foreign_scope.clone();
        foreign_receipt.core.content = Some(foreign_owner.clone());
        apply(
            &storage,
            make_changeset(foreign_scope, vec![foreign_receipt]),
        )
        .await;
        let mut later_receipt = make_node(&artifact, "pin-receipt", later.value());
        later_receipt.core.kind = "work.receipt".into();
        later_receipt.core.content = Some(foreign_owner);
        apply(&storage, make_changeset(scope.clone(), vec![later_receipt])).await;
        let receipts: Vec<_> = storage
            .work_receipt_edges_at(
                &scope,
                std::slice::from_ref(&local_id),
                &["reader".into()],
                at,
            )
            .try_collect()
            .await
            .expect("receipt edges");
        let mut actual: Vec<_> = receipts.into_iter().map(|edge| edge.from).collect();
        let mut expected: Vec<_> = sources.into_iter().map(|node| node.core.id).collect();
        actual.sort();
        expected.sort();
        assert_eq!(actual, expected);
        let selected: Vec<_> = storage
            .edges_by_ids_at(&scope, &[local_id], true, &["on".into()], at)
            .try_collect()
            .await
            .expect("kind-filtered edges");
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].relation_kind.as_deref(), Some("on"));
    }

    #[tokio::test]
    async fn validated_receipt_source_routes_keep_historical_pin() {
        use futures::TryStreamExt;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let later = Snapshot::committed(2).expect("later");
        let target = make_node(&artifact, "source-history-target", at.value());
        let target_id = target.core.id.clone();
        let mut source = make_node(&artifact, "source-history", at.value());
        source.core.kind = "work.receipt".into();
        let source_id = source.core.id.clone();
        let mut edge = edge_between(
            &artifact,
            "source-history",
            "source-history-target",
            at.value(),
        );
        edge.relation_kind = Some("receipt_of".into());
        let mut changes = make_changeset(scope.clone(), vec![target, source.clone()]);
        changes.edges.push(edge);
        apply(&storage, changes).await;
        source.version = hylla_model::SnapshotWindow::open(later);
        apply(&storage, make_changeset(scope.clone(), vec![source])).await;
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("state")
            .generation;
        assert!(
            storage
                .publish_work_receipt_routes(
                    &scope,
                    generation,
                    &[
                        hylla_storage::WorkReceiptRoute {
                            node_id: source_id.clone(),
                            snapshot_start: at,
                            recipient: "old-reader".into()
                        },
                        hylla_storage::WorkReceiptRoute {
                            node_id: source_id.clone(),
                            snapshot_start: later,
                            recipient: "new-reader".into()
                        },
                    ]
                )
                .await
                .expect("publish")
        );
        for (pin, recipient, expected) in [
            (at, "old-reader", true),
            (at, "new-reader", false),
            (later, "old-reader", false),
            (later, "new-reader", true),
        ] {
            let found: Vec<_> = storage
                .work_receipt_edges_at(
                    &scope,
                    std::slice::from_ref(&target_id),
                    &[recipient.into()],
                    pin,
                )
                .try_collect()
                .await
                .expect("edges");
            assert_eq!(found.len(), usize::from(expected), "{pin:?} {recipient}");
        }
    }

    #[tokio::test]
    async fn validated_receipt_routes_keep_scope_and_edge_pin() {
        use futures::TryStreamExt;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let other = Scope::Artifact(
            ArtifactRef::new(artifact.artifact_id.clone(), "route-other").expect("other"),
        );
        let at = Snapshot::committed(1).expect("pin");
        let later = Snapshot::committed(2).expect("later");
        let target = make_node(&artifact, "route-pin-target", at.value());
        let target_id = target.core.id.clone();
        let mut source = make_node(&artifact, "route-pin-source", at.value());
        source.core.kind = "work.receipt".into();
        let source_id = source.core.id.clone();
        let mut edge = edge_between(
            &artifact,
            "route-pin-source",
            "route-pin-target",
            later.value(),
        );
        edge.relation_kind = Some("receipt_of".into());
        let mut changes = make_changeset(scope.clone(), vec![target, source]);
        changes.edges.push(edge);
        apply(&storage, changes).await;
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("state")
            .generation;
        let route = hylla_storage::WorkReceiptRoute {
            node_id: source_id.clone(),
            snapshot_start: at,
            recipient: "reader".into(),
        };
        storage
            .publish_work_receipt_routes(&scope, generation, std::slice::from_ref(&route))
            .await
            .expect("ready");
        for (pin, expected) in [(at, vec![]), (later, vec![source_id.clone()])] {
            let edges: Vec<_> = storage
                .work_receipt_edges_at(
                    &scope,
                    std::slice::from_ref(&target_id),
                    &["reader".into()],
                    pin,
                )
                .try_collect()
                .await
                .expect("pinned edges");
            assert_eq!(
                edges.into_iter().map(|edge| edge.from).collect::<Vec<_>>(),
                expected
            );
        }
        let alien = Scope::Artifact(
            ArtifactRef::new("route-alien", artifact.branch.clone()).expect("alien"),
        );
        let moved_id = source_id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET artifact_id='route-alien' WHERE node_id=?",
                    [&moved_id],
                )?;
                Ok(())
            })
            .await
            .expect("foreign artifact source");
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("invalidated artifact")
            .generation;
        let alien_generation = storage
            .work_receipt_projection_state(&alien)
            .await
            .expect("alien state")
            .generation;
        storage
            .publish_work_receipt_routes(&scope, generation, std::slice::from_ref(&route))
            .await
            .expect("local route");
        storage
            .publish_work_receipt_routes(&alien, alien_generation, std::slice::from_ref(&route))
            .await
            .expect("alien route");
        let edges: Vec<_> = storage
            .work_receipt_edges_at(
                &scope,
                std::slice::from_ref(&target_id),
                &["reader".into()],
                later,
            )
            .try_collect()
            .await
            .expect("source artifact");
        assert!(
            edges.is_empty(),
            "another artifact's source cannot validate a local edge"
        );
        let moved_id = source_id.to_string();
        let original_artifact = artifact.artifact_id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET artifact_id=? WHERE node_id=?",
                    [&original_artifact, &moved_id],
                )?;
                Ok(())
            })
            .await
            .expect("restore source artifact");
        let moved_id = source_id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET branch='route-other' WHERE node_id=?",
                    [&moved_id],
                )?;
                Ok(())
            })
            .await
            .expect("foreign source version");
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("invalidated")
            .generation;
        storage
            .publish_work_receipt_routes(&scope, generation, std::slice::from_ref(&route))
            .await
            .expect("local route");
        let foreign_generation = storage
            .work_receipt_projection_state(&other)
            .await
            .expect("foreign state")
            .generation;
        storage
            .publish_work_receipt_routes(&other, foreign_generation, std::slice::from_ref(&route))
            .await
            .expect("foreign route");
        let edges: Vec<_> = storage
            .work_receipt_edges_at(
                &scope,
                std::slice::from_ref(&target_id),
                &["reader".into()],
                later,
            )
            .try_collect()
            .await
            .expect("source scope");
        assert!(
            edges.is_empty(),
            "a foreign source node cannot validate a local edge"
        );
        let moved_id = source_id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET branch=? WHERE node_id=?",
                    [artifact.branch.as_str(), moved_id.as_str()],
                )?;
                Ok(())
            })
            .await
            .expect("restore source scope");
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("restored state")
            .generation;
        let foreign_generation = storage
            .work_receipt_projection_state(&other)
            .await
            .expect("foreign state")
            .generation;
        storage
            .publish_work_receipt_routes(&scope, generation, &[])
            .await
            .expect("empty local routes");
        storage
            .publish_work_receipt_routes(&other, foreign_generation, &[route])
            .await
            .expect("foreign routes");
        let edges: Vec<_> = storage
            .work_receipt_edges_at(
                &scope,
                std::slice::from_ref(&target_id),
                &["reader".into()],
                later,
            )
            .try_collect()
            .await
            .expect("scope isolated");
        assert!(
            edges.is_empty(),
            "another branch's route cannot authorize this receipt"
        );
        storage.conn.with_conn(|conn| {
            conn.execute("UPDATE work_receipt_projection_state SET validated_generation=NULL WHERE branch != 'route-other'", [])?;
            Ok(())
        }).await.expect("incomplete local state");
        let edges: Vec<_> = storage
            .work_receipt_edges_at(&scope, &[target_id], &["reader".into()], later)
            .try_collect()
            .await
            .expect("fallback");
        assert_eq!(
            edges.into_iter().map(|edge| edge.from).collect::<Vec<_>>(),
            vec![source_id],
            "foreign readiness cannot suppress local fallback"
        );
    }

    #[tokio::test]
    async fn validated_receipt_route_query_has_bounded_statement_work() {
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let target = make_node(&artifact, "route-target", at.value());
        let id = target.core.id.clone();
        let mut nodes = vec![target];
        let mut edges = Vec::new();
        let mut routes = Vec::new();
        let mut wanted = None;
        for index in 0..4096 {
            let key = format!("route-{index:05}");
            let mut node = make_node(&artifact, &key, at.value());
            node.core.kind = "work.receipt".into();
            let mut edge = edge_between(&artifact, &key, "route-target", at.value());
            edge.relation_kind = Some("receipt_of".into());
            if index == 2048 {
                wanted = Some(node.core.id.clone());
            }
            routes.push(hylla_storage::WorkReceiptRoute {
                node_id: node.core.id.clone(),
                snapshot_start: at,
                recipient: if index == 2048 {
                    "reader".into()
                } else {
                    format!("foreign-{index}")
                },
            });
            nodes.push(node);
            edges.push(edge);
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        apply(&storage, changes).await;
        let generation = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("state")
            .generation;
        assert!(
            storage
                .publish_work_receipt_routes(&scope, generation, &routes)
                .await
                .expect("validated fixture routes")
        );
        let read = SqliteStorage::work_receipt_edge_read(
            Layout::NullOpen,
            &scope,
            &[id],
            &["reader".into()],
            at,
        );
        let (sql, params) = read.chunk_sql(None, 256).expect("chunk SQL");
        let (plan, selected, steps, elapsed) = storage
            .conn
            .with_read(move |conn| {
                let plan = conn
                    .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                let started = std::time::Instant::now();
                let mut statement = conn.prepare(&sql)?;
                let mut selected = Vec::new();
                {
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    while let Some(row) = rows.next()? {
                        selected.push(row_to_edge(row)?.from);
                    }
                }
                Ok((
                    plan,
                    selected,
                    statement.get_status(rusqlite::StatementStatus::VmStep),
                    started.elapsed(),
                ))
            })
            .await
            .expect("production route query");
        assert_eq!(selected, vec![wanted.expect("selected receipt")]);
        eprintln!(
            "receipt route receipts=4096 selected=1 vm_steps={steps} query_prepare_drain={elapsed:?} plan={plan:?}"
        );
        assert!(
            plan.iter()
                .any(|step| step.contains("route") && step.contains("INDEX")),
            "{plan:?}"
        );
        assert!(steps < 1_000_000, "receipt route used {steps} VM steps");
    }

    fn artifact() -> ArtifactRef {
        test_artifact()
    }

    async fn apply(storage: &SqliteStorage, cs: ChangeSet) -> ApplyReport {
        storage.apply(cs).await.expect("apply")
    }

    fn edge_between(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        let from_id = NodeIdBuilder::new(artifact).segment(from).build();
        let to_id = NodeIdBuilder::new(artifact).segment(to).build();
        Edge {
            from: from_id,
            to: to_id,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: Tier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(version)),
        }
    }

    /// Snapshot dates can outlive endpoints; only retained windows define high water.
    #[tokio::test]
    async fn high_water_tracks_retained_closed_window_endpoints() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let start = Snapshot::committed(1).expect("start");
        let old_end = Snapshot::committed(3).expect("old end");
        let new_end = Snapshot::committed(2).expect("new end");
        for end in [old_end, new_end] {
            let mut node = make_node(&artifact, "closed", start.value());
            node.version = SnapshotWindow::open(start).close(end).expect("close");
            storage
                .apply(make_changeset(scope.clone(), vec![node]))
                .await
                .expect("write the same closed-window identity");
            assert_eq!(storage.high_water(&scope).await.expect("high water"), end);
        }
        let snapshot_max = storage
            .conn
            .with_read(move |conn| {
                let (kind, id, branch) = scope_columns(&scope);
                Ok(conn.query_row(
                    "SELECT COALESCE(MAX(snapshot), 0) FROM snapshots
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
                    (kind, id, branch),
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .await
            .expect("candidate snapshot seek");
        assert_eq!(
            snapshot_max,
            old_end.value(),
            "snapshot dates retain endpoints that no longer define high water"
        );
    }

    #[tokio::test]
    async fn high_water_tracks_retained_closed_edge_endpoints() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        for end in [3, 2] {
            let mut edge = edge_between(&artifact, "a", "b", 1);
            edge.version = edge.version.close(Snapshot::new(end)).expect("close");
            storage
                .apply(ChangeSet {
                    edges: vec![edge],
                    ..make_changeset(scope.clone(), vec![])
                })
                .await
                .expect("rewrite closed edge");
            assert_eq!(
                storage.high_water(&scope).await.expect("high water"),
                Snapshot::new(end)
            );
        }
    }

    #[tokio::test]
    async fn pinned_incoming_edges_seek_the_target_instead_of_scope_history() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let target = NodeIdBuilder::new(&artifact()).segment("target").build();
        let read = edge_keyset_read(
            Layout::NullOpen,
            &EdgeQuery {
                scope: Some(scope.clone()),
                to: Some(target),
                snapshot: Some(SnapshotPredicate::At(Snapshot::committed(2).expect("pin"))),
                ..Default::default()
            },
        );
        let (sql, params) = read.chunk_sql(None, 256).expect("chunk SQL");
        let plan = storage
            .conn
            .with_read(move |conn| {
                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(SqliteError::from)
            })
            .await
            .expect("plan");
        assert!(
            plan.iter()
                .any(|step| step.contains("idx_edges_into") && step.contains("to_id=?")),
            "pinned target must seek incoming history index: {plan:?}"
        );
        let targets = ["target-a", "target-b"]
            .map(|key| NodeIdBuilder::new(&artifact()).segment(key).build());
        let read = bulk_edge_keyset_read(
            Layout::NullOpen,
            &scope,
            &targets,
            true,
            &[],
            Snapshot::committed(2).expect("pin"),
        );
        let (sql, params) = read.chunk_sql(None, 256).expect("chunk SQL");
        let plan = storage
            .conn
            .with_read(move |conn| {
                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(SqliteError::from)
            })
            .await
            .expect("bulk plan");
        assert!(
            plan.iter().any(|step| step.contains("idx_edges_into")),
            "bulk incoming plan: {plan:?}"
        );
    }

    /// Each read of one endpoint's edges, by `from` or by `to`, at HEAD or at a
    /// pin, seeks an index on that endpoint in a scope of 200,000 edges. Its
    /// production statement, first chunk and resumed, plans a SEARCH of `edges`
    /// on the endpoint and no scan; any sort holds that endpoint's edges alone.
    /// A read costs a small share of the VM steps of a read no index serves:
    /// one edge kind that no row carries, which visits every row of the scope.
    /// The count of one endpoint's edges by label meets the same bounds.
    #[tokio::test]
    async fn each_single_endpoint_edge_read_seeks_in_a_large_scope() {
        const NODES: i64 = 50_000;
        const FAN_OUT: i64 = 4;
        const PROBES: i64 = 50;
        const CONTROL_RATIO: u64 = 100;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = |n: i64| {
            NodeIdBuilder::new(&artifact)
                .segment(format!("fn_{n:05}"))
                .build()
        };
        let prefix = id(0)
            .as_str()
            .strip_suffix("fn_00000")
            .expect("the segment ends the id")
            .to_owned();
        let (kind, artifact_id, branch) = scope_columns(&scope);
        let columns = (
            kind.to_owned(),
            artifact_id.to_owned(),
            branch.to_owned(),
            prefix,
        );
        let start = Snapshot::committed(1).expect("pin").value();
        // Every node calls FAN_OUT others spread over the scope, so each has
        // FAN_OUT edges out and, on average, as many in.
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    &format!("WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i + 1 FROM n WHERE i + 1 < {NODES})
                         INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, uuid, kind, name, snapshot_start)
                         SELECT ?1, ?2, ?3, ?4 || printf('fn_%05d', i), printf('row-%d', i), 'code.Function', 'f', {start} FROM n"),
                    (&columns.0, &columns.1, &columns.2, &columns.3),
                )?;
                conn.execute(
                    &format!(
                        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i + 1 FROM n WHERE i + 1 < {NODES}),
                              k(j) AS (VALUES(1) UNION ALL SELECT j + 1 FROM k WHERE j < {FAN_OUT})
                         INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                             relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start, from_row, to_row)
                         SELECT ?1, ?2, ?3, ?4 || printf('fn_%05d', i),
                                ?4 || printf('fn_%05d', (i * 7 + j * 1009) % {NODES}),
                                'depends_on', 'calls', 'test', 0.9, 'EXTRACTED', {start},
                                printf('row-%d', i), printf('row-%d', (i * 7 + j * 1009) % {NODES})
                         FROM n, k"
                    ),
                    (&columns.0, &columns.1, &columns.2, &columns.3),
                )?;
                Ok(())
            })
            .await
            .expect("seed the edges");

        let pin = Some(SnapshotPredicate::At(Snapshot::committed(1).expect("pin")));
        let mut faults = Vec::new();
        for (shape, snapshot, incoming) in [
            ("from at HEAD", None, false),
            ("to at HEAD", None, true),
            ("from at a pin", pin, false),
            ("to at a pin", pin, true),
        ] {
            let query = |endpoint: Option<NodeId>| {
                let (from, to) = if incoming {
                    (None, endpoint)
                } else {
                    (endpoint, None)
                };
                EdgeQuery {
                    scope: Some(scope.clone()),
                    from,
                    to,
                    snapshot,
                    ..Default::default()
                }
            };
            let control = {
                let before = storage.reader_vm_step_count();
                let rows = storage
                    .edges(EdgeQuery {
                        kinds: vec!["no_such_kind".into()],
                        ..query(None)
                    })
                    .count()
                    .await;
                assert_eq!(rows, 0);
                storage.reader_vm_step_count() - before
            };
            let before = storage.reader_vm_step_count();
            let mut rows = 0;
            for probe in 0..PROBES {
                let edges: Vec<_> = storage
                    .edges(query(Some(id(probe * (NODES / PROBES)))))
                    .collect()
                    .await;
                assert!(edges.iter().all(Result::is_ok), "{shape}: {edges:?}");
                rows += edges.len();
            }
            let each = (storage.reader_vm_step_count() - before) / PROBES as u64;
            assert!(
                rows >= PROBES as usize,
                "{shape}: the probes read {rows} edges"
            );

            let read = edge_keyset_read(Layout::NullOpen, &query(Some(id(0))));
            let endpoint = if incoming { "to_id=?" } else { "from_id=?" };
            let resume: Vec<Value> = read
                .keys
                .iter()
                .map(|key| Value::Text(format!("{key}-resume")))
                .collect();
            let mut plans = Vec::new();
            for after in [None, Some(resume)] {
                let (sql, params) = read.chunk_sql(after.as_deref(), 256).expect("chunk SQL");
                let plan = storage
                    .conn
                    .with_read(move |conn| {
                        conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                            .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                                row.get::<_, String>(3)
                            })?
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(SqliteError::from)
                    })
                    .await
                    .expect("plan");
                plans.push(plan);
            }
            // `edge_counts` runs outside the counted stream reads, so its
            // statement's VM steps are read off the statement itself.
            let count = |q: EdgeQuery| {
                let (sql, params) = edge_count_sql(Layout::NullOpen, &q);
                storage.conn.with_read(move |conn| {
                    let mut statement = conn.prepare(&sql)?;
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    let mut edges = 0;
                    while let Some(row) = rows.next()? {
                        edges += row.get::<_, i64>(3)?;
                    }
                    drop(rows);
                    let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
                    Ok::<_, SqliteError>((edges, u64::try_from(steps).unwrap_or(0)))
                })
            };
            let (none, count_control) = count(EdgeQuery {
                kinds: vec!["no_such_kind".into()],
                ..query(None)
            })
            .await
            .expect("control count");
            assert_eq!(none, 0, "{shape}");
            let mut counted = 0;
            let mut count_steps = 0;
            for probe in 0..PROBES {
                let (edges, steps) = count(query(Some(id(probe * (NODES / PROBES)))))
                    .await
                    .expect("count");
                counted += edges;
                count_steps += steps;
            }
            let count_each = count_steps / PROBES as u64;
            assert_eq!(
                usize::try_from(counted).expect("count"),
                rows,
                "{shape}: counts and reads differ"
            );
            let (sql, params) = edge_count_sql(Layout::NullOpen, &query(Some(id(0))));
            let count_plan = storage
                .conn
                .with_read(move |conn| {
                    conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(SqliteError::from)
                })
                .await
                .expect("count plan");
            eprintln!(
                "EDGE_READ {shape}: {each} steps a read; the unindexed control {control}; plans {plans:?}; \
                 {count_each} steps a count; its control {count_control}; plan {count_plan:?}"
            );
            let seeks = |plan: &Vec<String>| {
                plan.iter()
                    .any(|step| step.starts_with("SEARCH edges USING") && step.contains(endpoint))
                    && !plan.iter().any(|step| step.starts_with("SCAN"))
            };
            if !plans.iter().all(&seeks) || each * CONTROL_RATIO >= control {
                faults.push(format!(
                    "{shape}: {each} steps a read, the unindexed control {control}, plans {plans:?}"
                ));
            }
            if !seeks(&count_plan) || count_each * CONTROL_RATIO >= count_control {
                faults.push(format!(
                    "{shape} count: {count_each} steps a count, the unindexed control {count_control}, plan {count_plan:?}"
                ));
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    /// Drains `read` statement by statement, because a statement's VM steps are
    /// visible only from here. Returns `(rows, VM steps)`. It stops on an empty
    /// chunk, since the keyset clause drops the cursor's own row from a window
    /// that re-binds its identity, so a short chunk does not mean the end. It suits
    /// a read whose identities all have rows, since a run of absent ones stops it
    /// early, so callers assert the row count. It bounds statement work and does
    /// not exercise the stream's window state.
    async fn drain_counting_vm_steps<T: 'static>(
        storage: &SqliteStorage,
        read: KeysetRead,
        decode: fn(&Row<'_>) -> Result<T, SqliteError>,
    ) -> (usize, i32) {
        storage
            .conn
            .with_read(move |conn| {
                let mut after = None;
                let mut count = 0;
                let mut steps = 0;
                loop {
                    let (sql, params) = read.chunk_sql(after.as_deref(), 256)?;
                    let mut statement = conn.prepare(&sql)?;
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    let mut chunk = 0;
                    while let Some(row) = rows.next()? {
                        let _row = decode(row)?;
                        after = Some(chunk_row_key(row, &read.keys, read.keys.len())?);
                        chunk += 1;
                    }
                    drop(rows);
                    steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                    if chunk == 0 {
                        return Ok((count, steps));
                    }
                    count += chunk;
                }
            })
            .await
            .expect("drain")
    }

    #[tokio::test]
    async fn bulk_incoming_drain_has_bounded_statement_work() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let targets: Vec<_> = (0..16)
            .map(|n| {
                let node = make_node(&artifact, &format!("target-{n:03}"), at.value());
                let id = node.core.id.clone();
                nodes.push(node);
                id
            })
            .collect();
        for n in 0..4096 {
            let key = format!("source-{n:05}");
            nodes.push(make_node(&artifact, &key, at.value()));
            edges.push(edge_between(
                &artifact,
                &key,
                &format!("target-{:03}", n % 16),
                at.value(),
            ));
        }
        let closed = Snapshot::committed(2).expect("close");
        for n in 0..8192 {
            let key = format!("history-{n:05}");
            nodes.push(make_node(&artifact, &key, at.value()));
            let mut edge = edge_between(
                &artifact,
                &key,
                &format!("history-{:05}", (n + 1) % 8192),
                at.value(),
            );
            edge.version = edge.version.close(closed).expect("closed history");
            edges.push(edge);
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        storage.apply(changes).await.expect("fixture");
        let read = bulk_edge_keyset_read(
            Layout::NullOpen,
            &scope,
            &targets,
            true,
            &[],
            Snapshot::committed(3).expect("historical noise is closed"),
        );
        let (count, steps) = drain_counting_vm_steps(&storage, read, row_to_edge).await;
        assert_eq!(count, 4096);
        assert!(
            steps < 1_000_000,
            "bulk incoming drain used {steps} VM steps"
        );
    }

    /// The edges out of a list of ids are each a seek on `from_id`, with or
    /// without stats: never a range over every edge opened before the pin.
    #[tokio::test]
    async fn bulk_outgoing_edges_seek_each_source() {
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            let ids: Vec<NodeId> = ["comment/a", "question/b"]
                .iter()
                .map(|segment| NodeIdBuilder::new(&artifact).segment(*segment).build())
                .collect();
            let kinds = vec!["on".to_owned(), "answers".to_owned()];
            let at = Snapshot::committed(5).expect("pin");
            let (sql, params) = bulk_edge_keyset_read(&storage, &scope, &ids, false, &kinds, at)
                .chunk_sql(None, 256)
                .expect("chunk");
            let plan = plan_of(&storage, sql, params).await;
            let what = format!("the outgoing bulk edge read, analyzed {analyzed}");
            // The id list itself is the one scan the read may make.
            for refused in ["idx_edges_opened", "TEMP B-TREE", "BLOOM", "SCAN edges"] {
                assert!(
                    !plan.iter().any(|step| step.contains(refused)),
                    "{refused} in {what}: {plan:?}"
                );
            }
            assert_plan_holds(&plan, &["SEARCH edges", "from_id=?"], &what);
        }
    }

    #[tokio::test]
    async fn bulk_node_drain_does_not_revisit_the_full_identity_set_per_chunk() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let nodes: Vec<_> = (0..8192)
            .map(|n| make_node(&artifact, &format!("receipt-{n:05}"), at.value()))
            .collect();
        let ids: Vec<_> = nodes.iter().map(|node| node.core.id.clone()).collect();
        storage
            .apply(make_changeset(scope.clone(), nodes))
            .await
            .expect("fixture");
        let mut read = node_keyset_read(
            Layout::NullOpen,
            &NodeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
            NODE_COLUMNS,
        );
        read.restrict_to_identities(&ids);
        let (count, steps) = drain_counting_vm_steps(&storage, read, row_to_node).await;
        assert_eq!(count, 8192);
        assert!(steps < 1_000_000, "bulk node drain used {steps} VM steps");
    }

    /// One statement's query plan, one line per step.
    async fn plan_of(storage: &SqliteStorage, sql: String, params: Vec<Value>) -> Vec<String> {
        storage
            .conn
            .with_read(move |conn| {
                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(SqliteError::from)
            })
            .await
            .expect("plan")
    }

    /// A range over every row of a table, a scan of one by any alias, or a temp object
    /// that SQLite spills past its own small cache (sqlite.org/tempfiles.html). Each
    /// makes a read cost what the board holds, or write the disk.
    fn assert_no_whole_table_or_temp_object(plan: &[String], what: &str) {
        for refused in [
            "idx_nodes_opened",
            "idx_edges_opened",
            "MATERIALIZE",
            "AUTOMATIC",
            "TEMP B-TREE",
            "CO-ROUTINE",
        ] {
            assert!(
                !plan.iter().any(|step| step.contains(refused)),
                "{refused} in {what}: {plan:?}"
            );
        }
        assert!(
            !plan.iter().any(|step| step.starts_with("SCAN ")),
            "a scan in {what}: {plan:?}"
        );
    }

    fn assert_plan_holds(plan: &[String], needed: &[&str], what: &str) {
        assert!(
            plan.iter()
                .any(|step| needed.iter().all(|part| step.contains(part))),
            "no step of {what} holds {needed:?}: {plan:?}"
        );
    }

    /// A file of what a planner weighs: cards, closed versions, threads and receipts. Only
    /// `ANALYZE` gives a planner stats, so a plan's test runs on this file with and without.
    async fn populated_facts_store(analyzed: bool) -> SqliteStorage {
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let scene = FactsScene {
            archived: 20,
            closed_per_card: 2,
            receipts_per_item: 2,
            receipts_on_card: 2,
            closed_on_edges: 2,
            moved_away: 20,
            closed_per_item: 0,
        };
        storage
            .conn
            .execute_batch(&format!(
                "{}
                 {}",
                seed_facts_sql(&scene),
                if analyzed { "ANALYZE;" } else { "" }
            ))
            .await
            .expect("owned fixture");
        storage
    }

    /// What a board holds beside the open cards of `todo`. Each is what a column's read
    /// must not pay for.
    #[derive(Clone, Copy, Default)]
    struct FactsScene {
        archived: u32,
        closed_per_card: u32,
        receipts_per_item: u32,
        receipts_on_card: u32,
        closed_on_edges: u32,
        moved_away: u32,
        /// Closed versions of each comment, question and answer, all before its open one.
        closed_per_item: u32,
    }

    /// 100 open cards in `todo`, each with 10 comments and a question with an answer, at
    /// version 1,000,000 or later, in the artifact the tests' `artifact()` names.
    fn seed_facts_sql(scene: &FactsScene) -> String {
        let FactsScene {
            archived,
            closed_per_card,
            receipts_per_item,
            receipts_on_card,
            closed_on_edges,
            moved_away,
            closed_per_item,
        } = *scene;
        let scoped = {
            let artifact = artifact();
            format!(
                "'artifact','{}','{}'",
                artifact.artifact_id, artifact.branch
            )
        };
        let root = artifact().to_string();
        let edge = |from: &str, to: &str, relation: &str, table: &str| {
            format!(
                "INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                 SELECT {scoped},{from},{to},'depends_on','{relation}','fixture',1,'EXTRACTED',1000000 FROM {table};"
            )
        };
        // An open row ("NULL") leaves its end out, so the table's default gives
        // the open end.
        let node = |id: &str, kind: &str, start: &str, end: &str, content: &str, table: &str| {
            let (end_column, end_value) = match end {
                "NULL" => (String::new(), String::new()),
                end => (",snapshot_end".to_owned(), format!(",{end}")),
            };
            format!(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start{end_column},content)
                 SELECT {scoped},{id},'{kind}','n',{start}{end_value},{content} FROM {table};"
            )
        };
        let card_id = format!("'{root}/card/open-'||c");
        let comment_id = format!("'{root}/comment/'||c||'-'||i");
        let question_id = format!("'{root}/question/'||c");
        let answer_id = format!("'{root}/answer/'||c");
        let item_id = format!("'{root}/receipt/'||c||'-'||i||'-'||r");
        let card_receipt_id = format!("'{root}/receipt/card-'||c||'-'||cr");
        let todo = r#"'{"column":"todo"}'"#;
        let closed_start = "1000000*(v+1)";
        let closed_end = "1000000*(v+2)";
        let item_open = format!("1000000*({closed_per_item}+1)");
        [
            format!(
                "CREATE TEMP TABLE cards(c INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE items(i INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE closed(v INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE receipts(r INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE archived(a INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE moved(m INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE card_receipts(cr INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE closed_edges(ce INTEGER PRIMARY KEY);
                 CREATE TEMP TABLE closed_items(v INTEGER PRIMARY KEY);
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{closed_per_item}) INSERT INTO closed_items SELECT n FROM seq WHERE {closed_per_item}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{receipts_on_card}) INSERT INTO card_receipts SELECT n FROM seq WHERE {receipts_on_card}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{closed_on_edges}) INSERT INTO closed_edges SELECT n FROM seq WHERE {closed_on_edges}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<99) INSERT INTO cards SELECT n FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<9) INSERT INTO items SELECT n FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{closed_per_card}) INSERT INTO closed SELECT n FROM seq WHERE {closed_per_card}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{receipts_per_item}) INSERT INTO receipts SELECT n FROM seq WHERE {receipts_per_item}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{archived}) INSERT INTO archived SELECT n FROM seq WHERE {archived}>0;
                 WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n+1<{moved_away}) INSERT INTO moved SELECT n FROM seq WHERE {moved_away}>0;"
            ),
            node(&card_id, "work.card", &format!("1000000*({closed_per_card}+1)"), "NULL", todo, "cards"),
            node(&card_id, "work.card", closed_start, "1000000*(v+2)", todo, "cards, closed"),
            node(&comment_id, "work.comment", &item_open, "NULL", "'{}'", "cards, items"),
            node(&comment_id, "work.comment", closed_start, closed_end, "'{}'", "cards, items, closed_items"),
            edge(&comment_id, &card_id, "on", "cards, items"),
            node(&question_id, "work.question", &item_open, "NULL", "'{}'", "cards"),
            node(&question_id, "work.question", closed_start, closed_end, "'{}'", "cards, closed_items"),
            edge(&question_id, &card_id, "on", "cards"),
            node(&answer_id, "work.answer", &item_open, "NULL", "'{}'", "cards"),
            node(&answer_id, "work.answer", closed_start, closed_end, "'{}'", "cards, closed_items"),
            edge(&answer_id, &question_id, "answers", "cards"),
            node(&item_id, "work.receipt", "1000000", "NULL", "'{}'", "cards, items, receipts"),
            edge(&item_id, &comment_id, "receipt_of", "cards, items, receipts"),
            node(&card_receipt_id, "work.receipt", "1000000", "NULL", "'{}'", "cards, card_receipts"),
            edge(&card_receipt_id, &card_id, "receipt_of", "cards, card_receipts"),
            format!(
                "INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start,snapshot_end)
                 SELECT {scoped},'{root}/comment/gone-'||c||'-'||ce,{card_id},'depends_on','on','fixture',1,'EXTRACTED',1000000,2000000 FROM cards, closed_edges;"
            ),
            node(
                &format!("'{root}/card/archived-'||a"),
                "work.card",
                "1000000",
                "NULL",
                r#"'{"column":"todo","archived":true}'"#,
                "archived",
            ),
            node(
                &format!("'{root}/card/moved-'||m"),
                "work.card",
                "1000000",
                "2000000",
                todo,
                "moved",
            ),
            node(
                &format!("'{root}/card/moved-'||m"),
                "work.card",
                "2000000",
                "NULL",
                r#"'{"column":"elsewhere"}'"#,
                "moved",
            ),
            "DROP TABLE cards; DROP TABLE items; DROP TABLE closed; DROP TABLE receipts;
             DROP TABLE archived; DROP TABLE moved; DROP TABLE card_receipts; DROP TABLE closed_edges;
             DROP TABLE closed_items;"
                .to_owned(),
        ]
        .join("\n")
    }

    /// Every step of every facts read, on the pins a real read takes, with and without
    /// stats: a plan that is wrong on a file a read meets is wrong. A plan cannot see an
    /// index of the wrong shape, which `a_column_reads_cost_does_not_grow_with_history`
    /// sees. A Compact file has the indexes and no compact card rows, so the read that
    /// takes stored content seeks the same way.
    #[tokio::test]
    async fn card_facts_statements_seek_every_step_and_hold_no_temp_object() {
        let scope = Scope::Artifact(artifact());
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            for (at, metadata) in [
                Snapshot::committed(2).expect("pin"),
                Snapshot::working(2, 1).expect("pin"),
            ]
            .into_iter()
            .flat_map(|at| [(at, true), (at, false)])
            {
                for (driver, bound) in [
                    (CardFactsDriver::OneId, "a-card"),
                    (CardFactsDriver::OneColumn, "a-column"),
                ] {
                    let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
                        Layout::NullOpen,
                        &scope,
                        at,
                        metadata,
                        true,
                        driver,
                    );
                    params.push(Value::Text(bound.to_owned()));
                    let plan = plan_of(&storage, sql, params).await;
                    let what = format!("{bound} at {at:?} analyzed={analyzed} metadata={metadata}");
                    assert_no_whole_table_or_temp_object(&plan, &what);
                    assert_plan_holds(&plan, &["SEARCH first", "node_id=?"], &what);
                    let thread = "to_id=? AND <expr>>?";
                    assert_plan_holds(&plan, &["idx_work_on_into", thread], &what);
                    assert_plan_holds(&plan, &["idx_work_answers_into", thread], &what);
                    assert_plan_holds(&plan, &["SEARCH edges", "from_id=?"], &what);
                    assert_plan_holds(
                        &plan,
                        &["idx_work_card_live", "node_id=? AND <expr>>?"],
                        &what,
                    );
                    let place = plan
                        .iter()
                        .any(|step| step.contains("idx_work_card_open_place"));
                    assert_eq!(place, bound == "a-column", "{what}: {plan:?}");
                    if bound == "a-column" {
                        assert_plan_holds(
                            &plan,
                            &["idx_work_card_open_place", "<expr>=? AND <expr>>?"],
                            &what,
                        );
                    }
                }
            }
        }
    }

    /// A read with no work schema has no such index to seek, and still builds no temp
    /// object.
    #[tokio::test]
    async fn card_facts_statements_with_no_work_schema_hold_no_temp_object() {
        let scope = Scope::Artifact(artifact());
        let at = Snapshot::committed(2).expect("pin");
        let storage = store().await;
        for (driver, bound) in [
            (CardFactsDriver::OneId, "a-card"),
            (CardFactsDriver::OneColumn, "a-column"),
        ] {
            let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
                Layout::NullOpen,
                &scope,
                at,
                false,
                false,
                driver,
            );
            params.push(Value::Text(bound.to_owned()));
            let plan = plan_of(&storage, sql, params).await;
            for temp in ["MATERIALIZE", "AUTOMATIC", "TEMP B-TREE", "CO-ROUTINE"] {
                assert!(
                    !plan.iter().any(|step| step.contains(temp)),
                    "{temp} in {bound}: {plan:?}"
                );
            }
        }
    }

    /// The index names follow the indexes alone, and the content choice the compact card
    /// rows alone: a Compact file has the first and never the second. A name with no
    /// index behind it is refused by SQLite, so a file without them names none.
    #[test]
    fn card_facts_hints_follow_the_indexes_not_the_projection() {
        let scope = Scope::Artifact(artifact());
        let at = Snapshot::committed(2).expect("pin");
        let board_indexes = [
            "idx_work_card_live",
            "idx_work_card_open_place",
            "idx_work_on_into",
            "idx_work_answers_into",
        ];
        for (driver, place) in [
            (CardFactsDriver::OneId, false),
            (CardFactsDriver::OneColumn, true),
        ] {
            for metadata in [true, false] {
                let what = format!("place={place} metadata={metadata}");
                let (sql, _) = SqliteStorage::work_card_facts_query_with_metadata(
                    Layout::NullOpen,
                    &scope,
                    at,
                    metadata,
                    true,
                    driver,
                );
                for hint in [
                    "nodes INDEXED BY idx_work_card_live",
                    "edges INDEXED BY idx_work_on_into",
                    "edges INDEXED BY idx_work_answers_into",
                ] {
                    assert!(sql.contains(hint), "{what}: no {hint}: {sql}");
                }
                assert_eq!(
                    sql.contains("nodes INDEXED BY idx_work_card_open_place"),
                    place,
                    "{what}: {sql}"
                );
                assert_eq!(
                    sql.contains("work_addressed_"),
                    metadata,
                    "{what}: the content read: {sql}"
                );

                let (sql, _) = SqliteStorage::work_card_facts_query_with_metadata(
                    Layout::NullOpen,
                    &scope,
                    at,
                    metadata,
                    false,
                    driver,
                );
                for index in board_indexes {
                    assert!(!sql.contains(index), "{what}: {index} unindexed: {sql}");
                }
                assert!(
                    sql.contains("edges INDEXED BY idx_edges_into"),
                    "{what}: the corpus index every file has: {sql}"
                );
            }
        }
    }

    /// Every step of a column's order read, on the pins a real read takes, with and
    /// without stats, on both content sources: each seeks an index and none builds a
    /// temp object. Without the board indexes it names none of them and still builds
    /// no temp object.
    #[tokio::test]
    async fn card_orders_statement_seeks_every_step_and_holds_no_temp_object() {
        let scope = Scope::Artifact(artifact());
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            for (at, metadata) in [
                Snapshot::committed(2).expect("pin"),
                Snapshot::working(2, 1).expect("pin"),
            ]
            .into_iter()
            .flat_map(|at| [(at, true), (at, false)])
            {
                let (sql, mut params) = SqliteStorage::work_card_orders_query(
                    Layout::NullOpen,
                    &scope,
                    at,
                    metadata,
                    true,
                );
                assert_eq!(
                    sql.contains("work_addressed_"),
                    metadata,
                    "the content read: {sql}"
                );
                params.push(Value::Text("a-column".to_owned()));
                let plan = plan_of(&storage, sql, params).await;
                let what = format!("orders at {at:?} analyzed={analyzed} metadata={metadata}");
                assert_no_whole_table_or_temp_object(&plan, &what);
                assert_plan_holds(
                    &plan,
                    &["idx_work_card_open_place", "<expr>=? AND <expr>>?"],
                    &what,
                );
                let thread = "to_id=? AND <expr>>?";
                assert_plan_holds(&plan, &["idx_work_on_into", thread], &what);
                assert_plan_holds(&plan, &["idx_work_answers_into", thread], &what);
                assert_plan_holds(&plan, &["SEARCH edges", "from_id=?"], &what);
                assert_plan_holds(&plan, &["SEARCH first", "node_id=?"], &what);
                assert_plan_holds(
                    &plan,
                    &["idx_work_card_live", "node_id=? AND <expr>>?"],
                    &what,
                );
            }
        }
        let storage = store().await;
        let at = Snapshot::committed(2).expect("pin");
        let (sql, mut params) =
            SqliteStorage::work_card_orders_query(Layout::NullOpen, &scope, at, false, false);
        for index in [
            "idx_work_card_live",
            "idx_work_card_open_place",
            "idx_work_on_into",
            "idx_work_answers_into",
        ] {
            assert!(!sql.contains(index), "{index} unindexed: {sql}");
        }
        params.push(Value::Text("a-column".to_owned()));
        let plan = plan_of(&storage, sql, params).await;
        for temp in ["MATERIALIZE", "AUTOMATIC", "TEMP B-TREE", "CO-ROUTINE"] {
            assert!(
                !plan.iter().any(|step| step.contains(temp)),
                "{temp} with no work schema: {plan:?}"
            );
        }
    }

    /// The steps one column's order read runs, with the rows it returned.
    async fn orders_cost(storage: &SqliteStorage, at: Snapshot) -> (usize, i32) {
        let (sql, mut params) = SqliteStorage::work_card_orders_query(
            Layout::NullOpen,
            &Scope::Artifact(artifact()),
            at,
            true,
            true,
        );
        params.push(Value::Text("todo".to_owned()));
        let read = storage
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut count = 0;
                {
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    while rows.next()?.is_some() {
                        count += 1;
                    }
                }
                let counter = |status| statement.get_status(status);
                Ok((
                    count,
                    counter(rusqlite::StatementStatus::VmStep),
                    counter(rusqlite::StatementStatus::FullscanStep)
                        + counter(rusqlite::StatementStatus::Sort)
                        + counter(rusqlite::StatementStatus::AutoIndex),
                ))
            })
            .await
            .expect("the measured read");
        assert_eq!(read.2, 0, "a scan, a sort or an automatic index");
        (read.0, read.1)
    }

    /// A column's order read costs the same steps whatever the board holds outside the
    /// column, whatever receipts hang on its cards and comments, and whatever closed
    /// history its cards, edges and thread items hold. A thread item's seek starts at
    /// its latest version, so its closed versions are never read. Without stats every
    /// plan is fixed by its hints, so the steps are equal. That holds only while no seek
    /// reads a row past the one it wants: a walk that checks the next row of an index
    /// would pay one step more when a receipt sorts after the board's last item. Stats
    /// alone move a statement, as in
    /// `a_column_reads_cost_does_not_grow_with_history`.
    #[tokio::test]
    async fn a_column_orders_read_costs_its_column_alone() {
        let at = Snapshot::committed(100).expect("pin");
        let filed = |scene: FactsScene| async move {
            let storage = work_store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            storage
                .conn
                .execute_batch(&seed_facts_sql(&scene))
                .await
                .expect("owned fixture");
            storage
        };
        let base = filed(FactsScene::default()).await;
        let plain = orders_cost(&base, at).await;
        base.conn.execute_batch("ANALYZE;").await.expect("stats");
        let analyzed = orders_cost(&base, at).await;
        assert_eq!(plain.0, 100, "the column's cards");
        eprintln!(
            "order read vm_steps of 100 cards with 11 thread items each: {} ({} a card)",
            plain.1,
            plain.1 / 100
        );
        let scenes = [
            (
                "2,000 archived cards",
                FactsScene {
                    archived: 2_000,
                    ..FactsScene::default()
                },
            ),
            (
                "2,000 cards moved away",
                FactsScene {
                    moved_away: 2_000,
                    ..FactsScene::default()
                },
            ),
            (
                "100 receipts on each comment",
                FactsScene {
                    receipts_per_item: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "100 receipts on each card",
                FactsScene {
                    receipts_on_card: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "20 closed versions of each card",
                FactsScene {
                    closed_per_card: 20,
                    ..FactsScene::default()
                },
            ),
            (
                "100 closed comment edges into each card",
                FactsScene {
                    closed_on_edges: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "20 closed versions of each comment, question and answer",
                FactsScene {
                    closed_per_item: 20,
                    ..FactsScene::default()
                },
            ),
        ];
        for (what, scene) in scenes {
            let storage = filed(scene).await;
            let measured = orders_cost(&storage, at).await;
            eprintln!("order read vm_steps base={} {what}={}", plain.1, measured.1);
            assert_eq!(measured, plain, "{what}, no stats");
            storage.conn.execute_batch("ANALYZE;").await.expect("stats");
            let measured = orders_cost(&storage, at).await;
            assert_eq!(measured.0, analyzed.0, "{what}, stats: the cards it reads");
            assert!(
                measured.1.abs_diff(analyzed.1) <= (analyzed.1 / 32).unsigned_abs(),
                "{what}, stats: {} VM steps against {} with none of it",
                measured.1,
                analyzed.1
            );
        }
    }

    /// The order read returns what the facts read of the same column gives order, at
    /// every pin a column's history shows: a move away, a working close, an archive.
    #[tokio::test]
    async fn a_columns_order_read_at_each_pin_is_what_its_facts_give_order() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("pin");
        let mut moved = fact_card(&artifact, "moved", at(1).value(), r#"{"column":"todo"}"#);
        let archived = fact_card(&artifact, "archived", at(1).value(), r#"{"column":"todo"}"#);
        let pinned = fact_card(
            &artifact,
            "pinned",
            at(1).value(),
            r#"{"column":"todo","pinned":true}"#,
        );
        let edited = fact_card(&artifact, "edited", at(1).value(), r#"{"column":"todo"}"#);
        let mut changes = make_changeset(
            scope.clone(),
            vec![
                moved.clone(),
                archived.clone(),
                pinned,
                edited.clone(),
                thread_row(&artifact, "talk", "work.comment", at(1).value()),
                thread_row(&artifact, "ask", "work.question", at(1).value()),
            ],
        );
        changes
            .edges
            .push(relation(&artifact, "talk", "edited", "on", at(1).value()));
        changes
            .edges
            .push(relation(&artifact, "ask", "pinned", "on", at(1).value()));
        apply(&storage, changes).await;
        let edited_id = edited.core.id.to_string();
        let working_close = Snapshot::working(1, 1).expect("working").value();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2",
                    (working_close, &edited_id),
                )?;
                Ok(())
            })
            .await
            .expect("owned working close");
        moved.version = SnapshotWindow::open(at(2));
        moved.core.content = Some(r#"{"column":"away"}"#.to_owned());
        apply(&storage, make_changeset(scope.clone(), vec![moved])).await;
        let mut late_answer = make_changeset(
            scope.clone(),
            vec![thread_row(&artifact, "reply", "work.answer", at(3).value())],
        );
        late_answer.edges.push(relation(
            &artifact,
            "reply",
            "ask",
            "answers",
            at(3).value(),
        ));
        apply(&storage, late_answer).await;
        let mut gone = archived;
        gone.version = SnapshotWindow::open(at(4));
        gone.core.content = Some(r#"{"column":"todo","archived":true}"#.to_owned());
        apply(&storage, make_changeset(scope.clone(), vec![gone])).await;
        let columns = ["todo".to_owned(), "away".to_owned()];
        for (pin, open) in [(1, 4), (2, 4), (3, 4), (4, 3)] {
            let facts = storage
                .work_card_facts_of(&scope, &Columns(columns.to_vec()), at(pin))
                .await
                .expect("the facts read");
            let orders = storage
                .work_card_orders_in(&scope, &columns, at(pin))
                .await
                .expect("the order read");
            let expected: Vec<_> = facts
                .iter()
                .map(hylla_storage::WorkCardOrder::from)
                .collect();
            assert_eq!(orders, expected, "pin {pin}");
            assert_eq!(orders.len(), open, "pin {pin}");
        }
        let pinned = storage
            .work_card_orders_in(&scope, &columns, at(3))
            .await
            .expect("the order read")
            .into_iter()
            .find(|order| order.pinned)
            .expect("the pinned card");
        assert_eq!(pinned.active, at(3), "the late answer is its activity");
    }

    /// The other reads a named card takes each stay on what they name: the settings
    /// requests alone, and the ids that share a start.
    #[tokio::test]
    async fn the_named_reads_side_reads_seek_what_they_name() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            let at = Snapshot::committed(2).expect("pin");
            let read =
                SqliteStorage::work_pending_request_read(Layout::NullOpen, scope.clone(), at, true);
            let (sql, params) = read.chunk_sql(None, 256).expect("chunk");
            let plan = plan_of(&storage, sql, params).await;
            let what = format!("pending requests analyzed={analyzed}");
            assert_no_whole_table_or_temp_object(&plan, &what);
            assert_plan_holds(&plan, &["SEARCH nodes", "idx_work_requests"], &what);

            let (sql, params) = node_ids_starting_query(&scope, &format!("{artifact}/card/open-"));
            let plan = plan_of(&storage, sql, params).await;
            let what = format!("ids by a key's start analyzed={analyzed}");
            assert_no_whole_table_or_temp_object(&plan, &what);
            assert_plan_holds(&plan, &["SEARCH nodes", "node_id>? AND node_id<?"], &what);
        }
    }

    /// Answered questions are history, and a named read must not pay for them: the
    /// requests are found through their own index, whatever the ordinary questions hold.
    /// One row of bad JSON stays among them, so it reaches the reader.
    #[tokio::test]
    async fn pending_requests_cost_does_not_grow_with_answered_questions() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let root = artifact.to_string();
        let filed = |questions: u32| {
            let root = root.clone();
            let scoped = format!(
                "'artifact','{}','{}'",
                artifact.artifact_id, artifact.branch
            );
            async move {
                let storage = work_store().await;
                storage
                    .ensure_work_receipt_schema()
                    .await
                    .expect("work schema");
                storage
                    .conn
                    .execute_batch(&format!(
                        "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<{questions})
                         INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                         SELECT {scoped},'{root}/question/asked-'||n,'work.question','n',1000000,'{{}}' FROM seq WHERE n<{questions};
                         WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<{questions})
                         INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                         SELECT {scoped},'{root}/answer/'||n,'{root}/question/asked-'||n,'depends_on','answers','fixture',1,'EXTRACTED',1000000 FROM seq WHERE n<{questions};
                         INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content) VALUES
                         ({scoped},'{root}/question/request-open','work.question','n',1000000,'{{\"settings_approval\":{{\"state\":\"request\"}}}}'),
                         ({scoped},'{root}/question/request-torn','work.question','n',1000000,'{{');"
                    ))
                    .await
                    .expect("owned fixture");
                storage
            }
        };
        let read = |storage: &SqliteStorage| {
            let (sql, params) =
                SqliteStorage::work_pending_request_read(Layout::NullOpen, scope.clone(), at, true)
                    .chunk_sql(None, 256)
                    .expect("chunk");
            let conn = storage.conn.clone();
            async move {
                conn.with_read(move |conn| {
                    let mut statement = conn.prepare(&sql)?;
                    let mut found = Vec::new();
                    {
                        let mut rows =
                            statement.query(rusqlite::params_from_iter(params.iter()))?;
                        while let Some(row) = rows.next()? {
                            found.push(row.get::<_, String>(0)?);
                        }
                    }
                    Ok((
                        found,
                        statement.get_status(rusqlite::StatementStatus::VmStep),
                    ))
                })
                .await
                .expect("the measured read")
            }
        };
        let few = filed(0).await;
        let many = filed(2_000).await;
        let (found, base) = read(&few).await;
        let requests = vec![
            format!("{root}/question/request-open"),
            format!("{root}/question/request-torn"),
        ];
        assert_eq!(found, requests);
        let (found, measured) = read(&many).await;
        assert_eq!(found, requests);
        eprintln!("pending requests vm_steps base={base} answered_2000={measured}");
        assert_eq!(
            measured, base,
            "the read walked ordinary questions: {measured} VM steps against {base}"
        );
    }

    /// A plan cannot see an index of the wrong shape: it reads the same with every
    /// archived card and closed version walked. The statement's own counters do. A
    /// read of a column costs what the column's open cards hold, a read of one card
    /// what that card holds, whatever else the board has come to hold, and neither
    /// takes a scan, a sort or an automatic index.
    #[tokio::test]
    async fn a_column_reads_cost_does_not_grow_with_history() {
        let scope = Scope::Artifact(artifact());
        let at = Snapshot::committed(100).expect("pin");
        let cost = |storage: &SqliteStorage, driver: CardFactsDriver, bound: &str| {
            let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
                Layout::NullOpen,
                &scope,
                at,
                true,
                true,
                driver,
            );
            params.push(Value::Text(bound.to_owned()));
            let conn = storage.conn.clone();
            async move {
                conn.with_read(move |conn| {
                    let mut statement = conn.prepare(&sql)?;
                    let mut count = 0;
                    {
                        let mut rows =
                            statement.query(rusqlite::params_from_iter(params.iter()))?;
                        while rows.next()?.is_some() {
                            count += 1;
                        }
                    }
                    let counter = |status| statement.get_status(status);
                    Ok((
                        count,
                        counter(rusqlite::StatementStatus::VmStep),
                        counter(rusqlite::StatementStatus::FullscanStep),
                        counter(rusqlite::StatementStatus::Sort),
                        counter(rusqlite::StatementStatus::AutoIndex),
                    ))
                })
                .await
                .expect("the measured read")
            }
        };
        let filed = |scene: FactsScene| async move {
            let storage = work_store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            storage
                .conn
                .execute_batch(&seed_facts_sql(&scene))
                .await
                .expect("owned fixture");
            storage
        };
        let named = format!("{}/card/open-0", artifact());
        let reads = [
            ("column", CardFactsDriver::OneColumn, "todo", 100),
            ("named", CardFactsDriver::OneId, named.as_str(), 1),
        ];
        let base = filed(FactsScene::default()).await;
        let mut plain = Vec::new();
        let mut analyzed = Vec::new();
        for (_, driver, bound, _) in reads {
            plain.push(cost(&base, driver, bound).await);
        }
        base.conn.execute_batch("ANALYZE;").await.expect("stats");
        for (_, driver, bound, _) in reads {
            analyzed.push(cost(&base, driver, bound).await);
        }
        let scenes = [
            (
                "2,000 archived cards",
                FactsScene {
                    archived: 2_000,
                    ..FactsScene::default()
                },
            ),
            (
                "20 closed versions of each card",
                FactsScene {
                    closed_per_card: 20,
                    ..FactsScene::default()
                },
            ),
            (
                "100 receipts on each comment",
                FactsScene {
                    receipts_per_item: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "100 receipts on each card",
                FactsScene {
                    receipts_on_card: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "100 closed comment edges into each card",
                FactsScene {
                    closed_on_edges: 100,
                    ..FactsScene::default()
                },
            ),
            (
                "2,000 cards moved away",
                FactsScene {
                    moved_away: 2_000,
                    ..FactsScene::default()
                },
            ),
        ];
        for (what, scene) in scenes {
            let storage = filed(scene).await;
            for stats in [false, true] {
                if stats {
                    storage.conn.execute_batch("ANALYZE;").await.expect("stats");
                }
                for (index, (read, driver, bound, cards)) in reads.into_iter().enumerate() {
                    let starts = if stats { &analyzed } else { &plain };
                    let start = starts[index];
                    assert_eq!(start.0, cards, "{read}: the cards it reads");
                    let measured = cost(&storage, driver, bound).await;
                    eprintln!(
                        "{read} read vm_steps stats={stats} base={} {what}={}",
                        start.1, measured.1
                    );
                    assert_eq!(measured.0, cards, "{read}: {what}");
                    // A walked row costs tens of steps, and the smallest scene adds
                    // thousands of rows. Stats alone move a statement this much.
                    assert!(
                        measured.1.abs_diff(start.1) <= (start.1 / 32).unsigned_abs(),
                        "{read}: {what}: stats={stats}: {} VM steps against {} with none of it",
                        measured.1,
                        start.1
                    );
                    assert_eq!(
                        (measured.2, measured.3, measured.4),
                        (0, 0, 0),
                        "{read}: {what}: a scan, a sort or an automatic index"
                    );
                }
            }
        }
    }

    /// An index holds no bound value, so the end key's scale is a literal in its text.
    #[test]
    fn the_live_end_keys_scale_is_the_snapshot_scale() {
        assert!(
            WORK_LIVE_END.contains(&format!("snapshot_end % {} <> 0", Snapshot::SCALE)),
            "{WORK_LIVE_END}"
        );
    }

    /// A column's read seeks on where a card sits and on its end, each of which a pin
    /// sees differently. The seek must find what the whole statement's window finds.
    #[tokio::test]
    async fn a_column_read_at_each_pin_finds_what_an_id_read_at_that_pin_finds() {
        use hylla_storage::WorkCardSelection::{Columns, Ids};
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("pin");
        let mut moved_early = fact_card(&artifact, "early", at(1).value(), r#"{"column":"todo"}"#);
        let moved_late = fact_card(&artifact, "late", at(1).value(), r#"{"column":"todo"}"#);
        let stays = fact_card(&artifact, "stays", at(1).value(), r#"{"column":"todo"}"#);
        let edited = fact_card(&artifact, "edited", at(1).value(), r#"{"column":"todo"}"#);
        let ids = [
            moved_early.core.id.clone(),
            moved_late.core.id.clone(),
            stays.core.id.clone(),
            edited.core.id.clone(),
        ];
        let edited_id = edited.core.id.to_string();
        apply(
            &storage,
            make_changeset(
                scope.clone(),
                vec![moved_early.clone(), moved_late.clone(), stays, edited],
            ),
        )
        .await;
        // A working close with no committed successor: every committed pin still sees
        // this row, though its end is below them.
        let working_close = Snapshot::working(1, 1).expect("working").value();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2",
                    (working_close, &edited_id),
                )?;
                Ok(())
            })
            .await
            .expect("owned working close");
        moved_early.version = SnapshotWindow::open(at(2));
        moved_early.core.content = Some(r#"{"column":"away"}"#.to_owned());
        apply(&storage, make_changeset(scope.clone(), vec![moved_early])).await;
        let mut gone_late = moved_late;
        gone_late.version = SnapshotWindow::open(at(4));
        gone_late.core.content = Some(r#"{"column":"todo","archived":true}"#.to_owned());
        apply(&storage, make_changeset(scope.clone(), vec![gone_late])).await;
        for (pin, expected) in [(1, 4), (2, 3), (3, 3), (4, 2)] {
            let column = storage
                .work_card_facts_of(&scope, &Columns(vec!["todo".to_owned()]), at(pin))
                .await
                .expect("the column's read");
            let named = storage
                .work_card_facts_of(&scope, &Ids(ids.to_vec()), at(pin))
                .await
                .expect("the id read");
            let open: Vec<_> = named
                .into_iter()
                .filter(|fact| fact.column.as_deref() == Some("todo") && !fact.archived)
                .collect();
            assert_eq!(column, open, "pin {pin}");
            assert_eq!(column.len(), expected, "pin {pin}");
        }
    }

    /// Publishes `compact` for `card`'s one version and readies the projection.
    async fn forge_compact(
        storage: &SqliteStorage,
        scope: &Scope,
        card: &Node,
        at: Snapshot,
        compact: &serde_json::Value,
    ) {
        let state = storage
            .work_addressed_projection_state(scope)
            .await
            .expect("state");
        assert!(
            storage
                .publish_work_addressed_routes(
                    scope,
                    state.generation,
                    &[hylla_storage::WorkAddressedRoute {
                        node_id: card.core.id.clone(),
                        snapshot_start: at,
                        validation_content: compact.to_string(),
                        recipients: vec![],
                    }]
                )
                .await
                .expect("publish the forged row")
        );
    }

    /// The raw row decides which column finds a card and the compact row what it
    /// returns, so each way they can disagree stops each read that holds that row,
    /// naming it. A read of the column only the compact row names never holds the row:
    /// `check_card_place` names that limit.
    #[tokio::test]
    async fn a_forged_projection_row_is_refused_on_every_read_that_holds_it() {
        use hylla_storage::WorkCardSelection::{Columns, Ids};
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        for (raw, compact, column) in [
            (
                serde_json::json!({"column":"todo"}),
                serde_json::json!({"column":"other"}),
                Some("todo"),
            ),
            (
                serde_json::json!({"column":"todo"}),
                serde_json::json!({"column":"todo","archived":true}),
                Some("todo"),
            ),
            (
                serde_json::json!({"column":"todo"}),
                serde_json::json!({}),
                Some("todo"),
            ),
            (
                serde_json::json!({"column":"todo","archived":true}),
                serde_json::json!({"column":"todo"}),
                None,
            ),
            (
                serde_json::json!({"column":"todo","pinned":false}),
                serde_json::json!({"column":"todo","pinned":true}),
                Some("todo"),
            ),
            (
                serde_json::json!({"column":"todo","pinned":true}),
                serde_json::json!({"column":"todo"}),
                Some("todo"),
            ),
        ] {
            let storage = work_store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let card = fact_card(&artifact, "forged", at.value(), &raw.to_string());
            let id = card.core.id.clone();
            apply(&storage, make_changeset(scope.clone(), vec![card.clone()])).await;
            forge_compact(&storage, &scope, &card, at, &compact).await;
            let mut reads = vec![
                every_card(&storage, &scope, at).await,
                storage
                    .work_card_facts_of(&scope, &Ids(vec![id.clone()]), at)
                    .await,
            ];
            if let Some(column) = column {
                reads.push(
                    storage
                        .work_card_facts_of(&scope, &Columns(vec![column.to_owned()]), at)
                        .await,
                );
                let order = storage
                    .work_card_orders_in(&scope, &[column.to_owned()], at)
                    .await;
                assert!(
                    matches!(&order, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                    "the order read: raw {raw} compact {compact}: {order:?}"
                );
            }
            for read in reads {
                assert!(
                    matches!(&read, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                    "raw {raw} compact {compact}: {read:?}"
                );
            }
        }
    }

    /// A ready projection holds a compact row for each version, so a version with none
    /// is damage on that card. The read names the card, not only a driver fault.
    #[tokio::test]
    async fn a_card_version_with_no_compact_row_is_refused_naming_the_card() {
        use hylla_storage::WorkCardSelection::{Columns, Ids};
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let card = fact_card(&artifact, "routeless", at.value(), r#"{"column":"todo"}"#);
        let id = card.core.id.clone();
        apply(&storage, make_changeset(scope.clone(), vec![card.clone()])).await;
        forge_compact(
            &storage,
            &scope,
            &card,
            at,
            &serde_json::json!({"column":"todo"}),
        )
        .await;
        storage
            .conn
            .execute_batch("DELETE FROM work_addressed_versions;")
            .await
            .expect("owned fixture");
        for read in [
            every_card(&storage, &scope, at).await,
            storage
                .work_card_facts_of(&scope, &Ids(vec![id.clone()]), at)
                .await,
            storage
                .work_card_facts_of(&scope, &Columns(vec!["todo".to_owned()]), at)
                .await,
        ] {
            assert!(
                matches!(&read, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                "no compact row: {read:?}"
            );
        }
        let order = storage
            .work_card_orders_in(&scope, &["todo".to_owned()], at)
            .await;
        assert!(
            matches!(&order, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
            "the order read, no compact row: {order:?}"
        );
    }

    /// A run's card sits in the column its raw body names. A compact row that lost the
    /// body would return it from that column's read as a card in no column, and a move
    /// would write the column's order without it.
    #[tokio::test]
    async fn a_columns_read_refuses_a_run_cards_compact_row_with_no_place() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let card = fact_card(&artifact, "run-card", at.value(), r#"{"body":"todo"}"#);
        let mut changes = make_changeset(
            scope.clone(),
            vec![
                card.clone(),
                thread_row(&artifact, "a-run", "work.run", at.value()),
            ],
        );
        changes.edges.push(relation(
            &artifact,
            "run-card",
            "a-run",
            "step_of",
            at.value(),
        ));
        apply(&storage, changes).await;
        forge_compact(&storage, &scope, &card, at, &serde_json::json!({})).await;
        let refused = storage
            .work_card_facts_of(&scope, &Columns(vec!["todo".to_owned()]), at)
            .await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == card.core.id),
            "a run's card with no compact place: {refused:?}"
        );
        let order = storage
            .work_card_orders_in(&scope, &["todo".to_owned()], at)
            .await;
        assert!(
            matches!(&order, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == card.core.id),
            "the order read, a run's card with no compact place: {order:?}"
        );
    }

    /// A column-less card whose body happens to name a column is not in it, so a bad
    /// flag on it stops no read of that column. The same body under an open step puts
    /// the card there, and then the flag is the column's to refuse.
    #[tokio::test]
    async fn a_column_less_card_with_no_open_step_is_in_no_column() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let keep = fact_card(&artifact, "in-column", at.value(), r#"{"column":"todo"}"#);
        let keep_id = keep.core.id.clone();
        let loose = fact_card(
            &artifact,
            "loose",
            at.value(),
            r#"{"body":"todo","pinned":1}"#,
        );
        apply(
            &storage,
            make_changeset(scope.clone(), vec![keep, loose.clone()]),
        )
        .await;
        let todo = Columns(vec!["todo".to_owned()]);
        let found = storage
            .work_card_facts_of(&scope, &todo, at)
            .await
            .expect("a card with no place in the column stops nothing");
        assert_eq!(
            found.iter().map(|fact| &fact.id).collect::<Vec<_>>(),
            [&keep_id]
        );
        let orders = storage
            .work_card_orders_in(&scope, &["todo".to_owned()], at)
            .await
            .expect("nor the order read");
        assert_eq!(
            orders.iter().map(|order| &order.id).collect::<Vec<_>>(),
            [&keep_id]
        );
        let mut changes = make_changeset(
            scope.clone(),
            vec![thread_row(&artifact, "a-run", "work.run", at.value())],
        );
        changes
            .edges
            .push(relation(&artifact, "loose", "a-run", "step_of", at.value()));
        apply(&storage, changes).await;
        let refused = storage.work_card_facts_of(&scope, &todo, at).await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == loose.core.id),
            "a run's card sits in the column its body names: {refused:?}"
        );
        let order = storage
            .work_card_orders_in(&scope, &["todo".to_owned()], at)
            .await;
        assert!(
            matches!(&order, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == loose.core.id),
            "the order read: a run's card sits in the column its body names: {order:?}"
        );
    }

    /// Two windows of one card open at one pin: which holds the truth is unknowable, so
    /// no read picks one, including the read of a column that holds only one of them. A
    /// closed version between the two hides nothing. Naming one card twice reads one row
    /// twice, which is no damage.
    #[tokio::test]
    async fn a_card_with_two_windows_open_at_the_pin_is_refused_by_every_read() {
        use hylla_storage::WorkCardSelection::{Columns, Ids, IdsStarting};
        for (doubled_in, closed_between) in [("todo", false), ("other", false), ("other", true)] {
            let storage = work_store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            let committed = |n: i64| Snapshot::committed(n).expect("pin").value();
            let at = Snapshot::committed(3).expect("pin");
            let card = fact_card(&artifact, "doubled", committed(1), r#"{"column":"todo"}"#);
            let id = card.core.id.clone();
            apply(&storage, make_changeset(scope.clone(), vec![card])).await;
            let owned = id.to_string();
            let content = serde_json::json!({ "column": doubled_in }).to_string();
            let closed_from = committed(2);
            let closed_to = closed_between.then(|| committed(3));
            let open_from = committed(3);
            storage
                .conn
                .with_conn(move |conn| {
                    let double =
                        "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,snapshot_end,content)
                         SELECT scope_kind,artifact_id,branch,node_id,kind,name,?2,?3,?4 FROM nodes WHERE node_id = ?1 AND snapshot_start = ?5";
                    let double_open =
                        "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                         SELECT scope_kind,artifact_id,branch,node_id,kind,name,?2,?3 FROM nodes WHERE node_id = ?1 AND snapshot_start = ?4";
                    let first = committed(1);
                    if let Some(closed_to) = closed_to {
                        conn.execute(
                            double,
                            (&owned, closed_from, closed_to, "{\"column\":\"gone\"}", first),
                        )?;
                    }
                    conn.execute(double_open, (&owned, open_from, &content, first))?;
                    Ok(())
                })
                .await
                .expect("owned doubled row");
            let mut reads = vec![
                every_card(&storage, &scope, at).await,
                storage
                    .work_card_facts_of(&scope, &Ids(vec![id.clone()]), at)
                    .await,
                storage
                    .work_card_facts_of(&scope, &IdsStarting(id.to_string()), at)
                    .await,
                storage
                    .work_card_facts_of(&scope, &Columns(vec!["todo".to_owned()]), at)
                    .await,
            ];
            if doubled_in != "todo" {
                reads.push(
                    storage
                        .work_card_facts_of(&scope, &Columns(vec![doubled_in.to_owned()]), at)
                        .await,
                );
            }
            for read in reads {
                assert!(
                    matches!(&read, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                    "in {doubled_in}, closed between {closed_between}: {read:?}"
                );
            }
            for column in ["todo", doubled_in] {
                let order = storage
                    .work_card_orders_in(&scope, &[column.to_owned()], at)
                    .await;
                assert!(
                    matches!(&order, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                    "the order read of {column}, in {doubled_in}, closed between \
                     {closed_between}: {order:?}"
                );
            }
        }
    }

    /// Every card the pin sees, for a test that asks it of a whole small store. No tool
    /// reads the board this way: each names its cards or their column.
    async fn every_card(
        storage: &SqliteStorage,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, SqliteError> {
        storage
            .work_card_facts_of(
                scope,
                &hylla_storage::WorkCardSelection::IdsStarting(String::new()),
                at,
            )
            .await
    }

    fn fact_card(artifact: &ArtifactRef, name: &str, version: i64, content: &str) -> Node {
        let mut node = make_node(artifact, name, version);
        node.core.kind = "work.card".into();
        node.core.content = Some(content.to_owned());
        node
    }

    fn thread_row(artifact: &ArtifactRef, name: &str, kind: &str, version: i64) -> Node {
        let mut node = make_node(artifact, name, version);
        node.core.kind = kind.into();
        node.core.content = Some("{}".to_owned());
        node
    }

    fn relation(artifact: &ArtifactRef, from: &str, to: &str, kind: &str, version: i64) -> Edge {
        let mut edge = edge_between(artifact, from, to, version);
        edge.relation_kind = Some(kind.into());
        edge
    }

    /// A card's activity counts its `on` rows and, through them, the answers to its
    /// questions, each past the card's own version, and nothing else on the thread.
    #[tokio::test]
    async fn card_facts_thread_latest_follows_on_and_answers_edges_and_no_receipt() {
        use hylla_storage::WorkCardSelection;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("pin");
        let card = fact_card(
            &artifact,
            "exact-card",
            at(1).value(),
            r#"{"column":"todo"}"#,
        );
        let id = card.core.id.clone();
        apply(&storage, make_changeset(scope.clone(), vec![card])).await;
        let mut asked = make_changeset(
            scope.clone(),
            vec![thread_row(
                &artifact,
                "exact-question",
                "work.question",
                at(2).value(),
            )],
        );
        asked.edges.push(relation(
            &artifact,
            "exact-question",
            "exact-card",
            "on",
            at(2).value(),
        ));
        apply(&storage, asked).await;
        let mut answered = make_changeset(
            scope.clone(),
            vec![thread_row(
                &artifact,
                "exact-answer",
                "work.answer",
                at(3).value(),
            )],
        );
        answered.edges.push(relation(
            &artifact,
            "exact-answer",
            "exact-question",
            "answers",
            at(3).value(),
        ));
        apply(&storage, answered).await;
        let mut receipted = make_changeset(
            scope.clone(),
            vec![thread_row(
                &artifact,
                "exact-receipt",
                "work.receipt",
                at(4).value(),
            )],
        );
        receipted.edges.push(relation(
            &artifact,
            "exact-receipt",
            "exact-question",
            "receipt_of",
            at(4).value(),
        ));
        receipted.edges.push(relation(
            &artifact,
            "exact-receipt",
            "exact-card",
            "receipt_of",
            at(4).value(),
        ));
        apply(&storage, receipted).await;
        for (pin, latest) in [(1, 1), (2, 2), (3, 3), (4, 3)] {
            let whole = every_card(&storage, &scope, at(pin))
                .await
                .expect("every card");
            let one = storage
                .work_card_facts_of(&scope, &WorkCardSelection::Ids(vec![id.clone()]), at(pin))
                .await
                .expect("one card");
            assert_eq!(whole, one, "pin {pin}");
            assert_eq!(whole.len(), 1, "pin {pin}");
            assert_eq!(whole[0].current_start, at(1), "pin {pin}");
            assert_eq!(whole[0].thread_latest, at(latest), "pin {pin}");
            let orders = storage
                .work_card_orders_in(&scope, &["todo".to_owned()], at(pin))
                .await
                .expect("the order read");
            assert_eq!(
                orders,
                [hylla_storage::WorkCardOrder::from(&whole[0])],
                "pin {pin}"
            );
        }
    }

    /// A card's activity takes each counted row at the version the pin sees: an edited
    /// comment, question or answer gives its edit, an edit after the pin is not seen,
    /// and the card's own edit counts when it is later than its thread. The order read
    /// gives what the facts read gives, and both give the values written here.
    #[tokio::test]
    async fn an_order_reads_activity_is_each_rows_version_at_the_pin() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("pin");
        let todo = r#"{"column":"todo"}"#;
        let retitled = fact_card(&artifact, "retitled", at(1).value(), todo);
        let mut opened = make_changeset(
            scope.clone(),
            vec![
                fact_card(&artifact, "chat", at(1).value(), todo),
                fact_card(&artifact, "asked", at(1).value(), todo),
                fact_card(&artifact, "replied", at(1).value(), todo),
                retitled.clone(),
                thread_row(&artifact, "chat-note", "work.comment", at(1).value()),
                thread_row(&artifact, "asked-question", "work.question", at(1).value()),
                thread_row(
                    &artifact,
                    "replied-question",
                    "work.question",
                    at(1).value(),
                ),
                thread_row(&artifact, "replied-answer", "work.answer", at(1).value()),
            ],
        );
        opened.edges.extend([
            relation(&artifact, "chat-note", "chat", "on", at(1).value()),
            relation(&artifact, "asked-question", "asked", "on", at(1).value()),
            relation(
                &artifact,
                "replied-question",
                "replied",
                "on",
                at(1).value(),
            ),
            relation(
                &artifact,
                "replied-answer",
                "replied-question",
                "answers",
                at(1).value(),
            ),
        ]);
        apply(&storage, opened).await;
        let edits = |pin: i64| {
            [
                ("chat-note", "work.comment"),
                ("asked-question", "work.question"),
                ("replied-answer", "work.answer"),
            ]
            .into_iter()
            .map(|(name, kind)| {
                let mut row = thread_row(&artifact, name, kind, at(pin).value());
                row.core.content = Some(format!(r#"{{"body":"edit {pin}"}}"#));
                row
            })
            .collect::<Vec<_>>()
        };
        let mut second = make_changeset(scope.clone(), edits(2));
        second.nodes.push(thread_row(
            &artifact,
            "retitled-note",
            "work.comment",
            at(2).value(),
        ));
        second.edges.push(relation(
            &artifact,
            "retitled-note",
            "retitled",
            "on",
            at(2).value(),
        ));
        apply(&storage, second).await;
        let mut card_edit = retitled;
        card_edit.version = SnapshotWindow::open(at(3));
        card_edit.core.content = Some(r#"{"column":"todo","body":"retitled"}"#.to_owned());
        apply(&storage, make_changeset(scope.clone(), vec![card_edit])).await;
        apply(&storage, make_changeset(scope.clone(), edits(4))).await;
        // Each card's activity at pins 1 to 4.
        let active = [
            ("asked", [1, 2, 2, 4]),
            ("chat", [1, 2, 2, 4]),
            ("replied", [1, 2, 2, 4]),
            ("retitled", [1, 2, 3, 3]),
        ];
        let column = ["todo".to_owned()];
        for (index, pin) in (1..=4).enumerate() {
            let facts = storage
                .work_card_facts_of(&scope, &Columns(column.to_vec()), at(pin))
                .await
                .expect("the facts read");
            let orders = storage
                .work_card_orders_in(&scope, &column, at(pin))
                .await
                .expect("the order read");
            let from_facts: Vec<_> = facts
                .iter()
                .map(hylla_storage::WorkCardOrder::from)
                .collect();
            assert_eq!(orders, from_facts, "pin {pin}");
            let mut expected: Vec<_> = active
                .iter()
                .map(|(name, by_pin)| {
                    (
                        NodeIdBuilder::new(&artifact).segment(*name).build(),
                        at(by_pin[index]),
                    )
                })
                .collect();
            expected.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
            let found: Vec<_> = orders
                .iter()
                .map(|order| (order.id.clone(), order.active))
                .collect();
            assert_eq!(found, expected, "pin {pin}");
        }
    }

    /// An open edge over no row is damage on the card, whichever edge names it, and
    /// the read that reads that card says which card.
    #[tokio::test]
    async fn card_facts_refuse_a_missing_thread_endpoint_on_either_edge() {
        use hylla_storage::WorkCardSelection;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        for answers in [false, true] {
            let storage = work_store().await;
            let card = fact_card(&artifact, "torn-card", at.value(), r#"{"column":"todo"}"#);
            let id = card.core.id.clone();
            let mut changes = make_changeset(
                scope.clone(),
                vec![
                    card,
                    thread_row(&artifact, "torn-question", "work.question", at.value()),
                ],
            );
            changes.edges.push(relation(
                &artifact,
                "torn-question",
                "torn-card",
                "on",
                at.value(),
            ));
            changes.edges.push(if answers {
                relation(
                    &artifact,
                    "no-such-answer",
                    "torn-question",
                    "answers",
                    at.value(),
                )
            } else {
                relation(&artifact, "no-such-row", "torn-card", "on", at.value())
            });
            apply(&storage, changes).await;
            for refused in [
                every_card(&storage, &scope, at).await,
                storage
                    .work_card_facts_of(&scope, &WorkCardSelection::Ids(vec![id.clone()]), at)
                    .await,
                storage
                    .work_card_facts_of(
                        &scope,
                        &WorkCardSelection::Columns(vec!["todo".to_owned()]),
                        at,
                    )
                    .await,
            ] {
                assert!(
                    matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                    "answers={answers}: {refused:?}"
                );
            }
            let order = storage
                .work_card_orders_in(&scope, &["todo".to_owned()], at)
                .await;
            assert!(
                matches!(&order, Err(SqliteError::WorkNodeCorrupt { id: named, .. }) if *named == id),
                "the order read, answers={answers}: {order:?}"
            );
        }
    }

    /// A selection reads its cards and no others: a bad row outside it costs nothing
    /// and fails nothing, and the same row inside it is named.
    #[tokio::test]
    async fn a_card_selection_fails_on_the_rows_it_read_and_no_others() {
        use hylla_storage::WorkCardSelection::{Columns, Ids, IdsStarting};
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let v = at.value();
        let keep = fact_card(&artifact, "sel-keep", v, r#"{"column":"todo"}"#);
        let keep_id = keep.core.id.clone();
        let done = fact_card(
            &artifact,
            "sel-done",
            v,
            r#"{"column":"todo","archived":true}"#,
        );
        let done_id = done.core.id.clone();
        let bad = fact_card(&artifact, "sel-bad", v, r#"{"column":"other","pinned":1}"#);
        let bad_id = bad.core.id.clone();
        let torn = fact_card(&artifact, "sel-torn", v, "{");
        let torn_id = torn.core.id.clone();
        let numeric = fact_card(&artifact, "sel-numeric", v, r#"{"column":7}"#);
        let numeric_id = numeric.core.id.clone();
        apply(
            &storage,
            make_changeset(scope.clone(), vec![keep, done, bad, torn, numeric]),
        )
        .await;
        let read = |cards: hylla_storage::WorkCardSelection| {
            let storage = &storage;
            let scope = &scope;
            async move { storage.work_card_facts_of(scope, &cards, at).await }
        };
        let column = |name: &str| Columns(vec![name.to_owned()]);

        let todo = read(column("todo")).await.expect("the column it holds");
        assert_eq!(
            todo.iter().map(|fact| &fact.id).collect::<Vec<_>>(),
            [&keep_id],
            "an archived card takes no place in a column"
        );
        let named = read(Ids(vec![done_id.clone(), keep_id.clone(), keep_id.clone()]))
            .await
            .expect("named cards");
        assert_eq!(
            named.iter().map(|fact| &fact.id).collect::<Vec<_>>(),
            [&done_id, &keep_id],
            "in id order, once each, archived or not"
        );
        assert!(named[0].archived);
        let refused = read(column("other")).await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == bad_id),
            "a bad row in the column it read: {refused:?}"
        );
        let orders = storage
            .work_card_orders_in(&scope, &["todo".to_owned()], at)
            .await
            .expect("the order read of the column it holds");
        assert_eq!(
            orders.iter().map(|order| &order.id).collect::<Vec<_>>(),
            [&keep_id]
        );
        let refused = storage
            .work_card_orders_in(&scope, &["other".to_owned()], at)
            .await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == bad_id),
            "the order read: a bad row in the column it read: {refused:?}"
        );
        for damaged in [&bad_id, &torn_id, &numeric_id] {
            let refused = read(Ids(vec![damaged.clone()])).await;
            assert!(
                matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if id == damaged),
                "a bad row named: {refused:?}"
            );
        }
        let every = every_card(&storage, &scope, at).await;
        assert!(
            matches!(&every, Err(SqliteError::WorkNodeCorrupt { .. })),
            "a selection of every card reads them all: {every:?}"
        );
        let start = keep_id.as_str().trim_end_matches("keep").to_owned();
        let refused = read(IdsStarting(start.clone())).await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { .. })),
            "a bad row sharing the start: {refused:?}"
        );
        let found = read(IdsStarting(format!("{start}ke")))
            .await
            .expect("a start only one card shares");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, keep_id);
        assert!(
            read(IdsStarting(format!("{start}zz")))
                .await
                .expect("a start no card shares")
                .is_empty()
        );
        assert!(read(Ids(Vec::new())).await.expect("no ids").is_empty());
    }

    /// These indexes are the only way a board read finds what it names without reading
    /// others, so an existing file gains them on open, and that
    /// must not cost the file the projections it has already built. A shape nothing
    /// reads is dropped, because every card write would go on paying for it.
    #[tokio::test]
    async fn an_existing_work_file_gains_the_read_indexes_and_keeps_its_projections() {
        let storage = work_store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let card = fact_card(&artifact, "held", 1, r#"{"column":"todo"}"#);
        apply(&storage, make_changeset(scope.clone(), vec![card])).await;
        storage
            .conn
            .execute_batch(
                "DROP INDEX idx_work_card_open_place;
                 DROP INDEX idx_work_card_live;
                 DROP INDEX idx_work_on_into;
                 DROP INDEX idx_work_answers_into;
                 DROP INDEX idx_work_requests;
                 CREATE INDEX idx_work_card_place ON nodes (node_id) WHERE kind='work.card';",
            )
            .await
            .expect("an older file");
        let before = storage
            .work_addressed_projection_state(&scope)
            .await
            .expect("state");
        storage.ensure_work_receipt_schema().await.expect("reopen");
        let after = storage
            .work_addressed_projection_state(&scope)
            .await
            .expect("state");
        assert_eq!(after.generation, before.generation);
        for (name, wanted) in [
            ("idx_work_card_open_place", true),
            ("idx_work_card_live", true),
            ("idx_work_on_into", true),
            ("idx_work_answers_into", true),
            ("idx_work_requests", true),
            ("idx_work_card_place", false),
        ] {
            let present = storage
                .conn
                .with_read(move |conn| {
                    conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                        [name],
                        |row| row.get::<_, bool>(0),
                    )
                    .map_err(SqliteError::from)
                })
                .await
                .expect("index");
            assert_eq!(present, wanted, "{name}");
        }
    }

    #[test]
    fn the_text_above_a_prefix_bounds_exactly_its_range() {
        assert_eq!(text_above_prefix("a/b"), Some("a/c".to_owned()));
        assert_eq!(text_above_prefix("a\u{D7FF}"), Some("a\u{E000}".to_owned()));
        assert_eq!(text_above_prefix("a\u{10FFFF}"), Some("b".to_owned()));
        assert_eq!(text_above_prefix("\u{10FFFF}"), None);
        for inside in ["a/b", "a/b-", "a/b\u{10FFFF}", "a/b\u{10FFFF}z"] {
            assert!(inside < "a/c", "{inside}");
            assert!(inside >= "a/b", "{inside}");
        }
    }

    #[tokio::test]
    async fn board_activity_history_has_bounded_statement_work() {
        let storage = work_store().await;
        let scope = Scope::Artifact(ArtifactRef::new("history-board", "main").expect("scope"));
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                &format!("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 VALUES ('artifact','history-board','main','history-board@main/card','work.card','card',1000000,'{{\"column\":\"backlog\"}}');
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<1000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 SELECT 'artifact','history-board','main','question-'||n,'work.question','q',1000000,'{{}}' FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<1000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 SELECT 'artifact','history-board','main','answer-'||n,'work.answer','a',1000000,'{{}}' FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<54000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 SELECT 'artifact','history-board','main','noise-'||n,CASE WHEN n<=25000 THEN 'work.receipt' ELSE 'work.notice' END,'noise',1000000,'{{}}' FROM seq;
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,snapshot_end,content)
                 SELECT scope_kind,artifact_id,branch,node_id,kind,name,0,1000000,content FROM nodes;
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                 SELECT scope_kind,artifact_id,branch,node_id,'history-board@main/card','depends_on','on','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.question' AND {open};
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                 SELECT scope_kind,artifact_id,branch,node_id,replace(node_id,'answer-','question-'),'depends_on','answers','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.answer' AND {open};
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                 SELECT scope_kind,artifact_id,branch,node_id,'history-board@main/card','depends_on','receipt_of','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.receipt' AND {open};
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start,snapshot_end)
                 SELECT scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,0,1000000 FROM edges;", open = open_sql(""))
            )?;
            Ok(())
        }).await.expect("owned history fixture");
        let at = Snapshot::committed(1).expect("pin");
        let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
            Layout::NullOpen,
            &scope,
            at,
            false,
            false,
            CardFactsDriver::OneId,
        );
        params.push(Value::Text("history-board@main/card".to_owned()));
        let (count, steps) = storage
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut count = 0;
                {
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    while rows.next()?.is_some() {
                        count += 1;
                    }
                }
                Ok((
                    count,
                    statement.get_status(rusqlite::StatementStatus::VmStep),
                ))
            })
            .await
            .expect("production query");
        assert_eq!(count, 1);
        eprintln!("history board facts vm_steps={steps}");
        assert!(
            steps < 20_000_000,
            "history self-join used {steps} VM steps"
        );
        let facts = storage
            .work_card_facts_of(
                &scope,
                &hylla_storage::WorkCardSelection::IdsStarting(
                    "history-board@main/card".to_owned(),
                ),
                at,
            )
            .await
            .expect("decoded facts");
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].key, "card");
    }

    #[tokio::test]
    async fn delta_statements_seek_past_unrelated_rows() {
        let storage = work_store().await;
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 SELECT 'artifact', 'history', 'main', 'n-' || n, 'work.comment', 'n', n * 1000000 FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, algo_provenance,
                     confidence, confidence_tier, snapshot_start)
                 SELECT 'artifact', 'history', 'main', 'n-' || n, 'root', 'depends_on', 'test', 1, 'extracted', n * 1000000 FROM seq;"
            )?;
            let scope = Scope::Artifact(ArtifactRef::new("history", "main").expect("scope"));
            for pred in [SnapshotPredicate::After(Snapshot::new(69999000000)), SnapshotPredicate::ClosedAfter(Snapshot::new(69999000000))] {
                for (table, read) in [
                    ("nodes", node_keyset_read(Layout::NullOpen, &NodeQuery { scope: Some(scope.clone()), snapshot: Some(pred), ..NodeQuery::default() }, NODE_COLUMNS)),
                    ("edges", edge_keyset_read(Layout::NullOpen, &EdgeQuery { scope: Some(scope.clone()), snapshot: Some(pred), ..EdgeQuery::default() })),
                ] {
                    let (sql, params) = read.chunk_sql(None, 1024)?;
                    let plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| row.get::<_, String>(3))?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut statement = conn.prepare(&sql)?;
                    let mut count = 0;
                    {
                        let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                        while rows.next()?.is_some() { count += 1; }
                    }
                    let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
                    eprintln!("DELTA_PLAN table={table} predicate={pred:?} rows={count} vm_steps={steps} fullscan_steps={} plan={plan:?} sql={sql}",
                        statement.get_status(rusqlite::StatementStatus::FullscanStep));
                    assert!(steps < 70000,
                        "a one-row delta must not step through every unrelated row: {table} {pred:?} steps={steps}");
                }
            }
            Ok(())
        }).await.expect("measure production delta SQL");
    }

    /// The end of an id range sits above everything the prefix starts, whichever
    /// character it ends in, and stays valid text.
    #[test]
    fn an_id_prefix_ends_at_the_next_character_with_a_successor() {
        assert_eq!(id_prefix_end("work/card/").as_deref(), Some("work/card0"));
        assert_eq!(id_prefix_end("work.").as_deref(), Some("work/"));
        assert_eq!(id_prefix_end("a\u{D7FF}").as_deref(), Some("a\u{E000}"));
        assert_eq!(id_prefix_end("ab\u{10FFFF}").as_deref(), Some("ac"));
        assert_eq!(id_prefix_end("\u{10FFFF}"), None);
        assert_eq!(id_prefix_end(""), None);
    }

    /// One id range on a scope of many other rows steps past none of them, in
    /// the production statement.
    #[tokio::test]
    async fn an_id_prefix_read_seeks_past_unrelated_rows() {
        let storage = work_store().await;
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 SELECT 'artifact', 'history', 'main', 'history@main/comment/' || n, 'work.comment', 'n', n * 1000000 FROM seq;
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 VALUES ('artifact', 'history', 'main', 'history@main/assignment/one', 'work.assignment', 'n', 1000000);"
            )?;
            let scope = Scope::Artifact(ArtifactRef::new("history", "main").expect("scope"));
            let (sql, params) = id_prefix_read(Layout::NullOpen, &scope, "history@main/assignment/").chunk_sql(None, 1024)?;
            let plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                .query_map(rusqlite::params_from_iter(params.iter()), |row| row.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut statement = conn.prepare(&sql)?;
            let mut count = 0;
            {
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                while rows.next()?.is_some() { count += 1; }
            }
            let steps = statement.get_status(rusqlite::StatementStatus::VmStep);
            eprintln!("ID_PREFIX_PLAN rows={count} vm_steps={steps} plan={plan:?}");
            assert_eq!(count, 1, "the one row in the range: {plan:?}");
            assert!(steps < 1000, "a one-row range stepped {steps} times: {plan:?}");
            Ok(())
        }).await.expect("measure the id range");
    }

    /// The production receipt statements, planned and run at 100 and at 10,000
    /// rows: each read and each Compact high-water statement seeks its key or
    /// index, never scans the table or sorts, and its VM work does not grow
    /// with the table.
    #[tokio::test]
    async fn each_receipt_read_and_the_high_water_seek_their_index() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
        let storage = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .expect("open");
        storage
            .configure_write_contention(
                crate::WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"),
            )
            .await
            .expect("contention");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let scope = Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap());
        let scale = Snapshot::SCALE;
        let item = |n: i64| format!("hylla.work@main/card/c{n:06}");
        let probes: Vec<NodeId> = (0..5)
            .map(|n| parse_node_id(&item(n)).expect("id"))
            .collect();

        // Rows `from..to`, one per number; the three `probe` rows come first.
        let seed = |from: i64, to: i64| {
            format!(
                "WITH RECURSIVE n(i) AS (VALUES({from}) UNION ALL SELECT i + 1 FROM n WHERE i + 1 < {to})
                 INSERT INTO work_receipts (item, recipient, delivered_at, seq)
                 SELECT printf('hylla.work@main/card/c%06d', i),
                        CASE WHEN i < 3 THEN 'probe' ELSE 'r' || (i % 50) END,
                        '2026-11-12T10:00:00.000000Z', {scale} * (i + 1) FROM n"
            )
        };
        let mut costs = Vec::new();
        for (from, to) in [(0, 100), (100, 10_000)] {
            storage
                .conn
                .execute_batch(&seed(from, to))
                .await
                .expect("seed");
            let since = Snapshot::new(scale * (to - 3));
            let mut cost = Vec::new();
            for (read, expected) in [
                (storage.work_receipts_of_items(&scope, &probes), 5),
                (
                    storage.work_receipts_of_recipients(&scope, &["probe".to_owned()]),
                    3,
                ),
                (storage.work_receipts_changed_since(&scope, since), 3),
            ] {
                let before = storage.reader_vm_step_count();
                let rows: Vec<_> = read.collect().await;
                assert_eq!(rows.len(), expected, "{rows:?}");
                assert!(rows.iter().all(Result::is_ok), "{rows:?}");
                cost.push(storage.reader_vm_step_count() - before);
            }
            let high = storage
                .conn
                .with_read(|conn| {
                    HIGH_WATER_COMPACT_SQL
                        .iter()
                        .map(|sql| {
                            let mut statement = conn.prepare(sql)?;
                            let value: i64 = statement.query_row((), |row| row.get(0))?;
                            Ok((
                                value,
                                statement.get_status(rusqlite::StatementStatus::VmStep),
                                statement.get_status(rusqlite::StatementStatus::FullscanStep),
                            ))
                        })
                        .collect::<Result<Vec<_>, SqliteError>>()
                })
                .await
                .expect("high water statements");
            assert_eq!(high[0].0, scale * to, "MAX(seq)");
            assert_eq!(high[1].0, 0, "no floor yet");
            assert!(high.iter().all(|(_, _, scan)| *scan == 0), "{high:?}");
            assert_eq!(
                storage.high_water(&scope).await.expect("mark"),
                Snapshot::new(scale * to)
            );
            eprintln!(
                "RECEIPT_READ_COST rows={to} vm_steps(items,recipients,since)={cost:?} \
                 high_water(value,VmStep,FullscanStep)={high:?}"
            );
            costs.push((cost, high));
        }
        assert_eq!(
            costs[0].0, costs[1].0,
            "receipt read VM work must not grow with the table"
        );
        for (small, large) in costs[0].1.iter().zip(&costs[1].1) {
            assert_eq!(small.1, large.1, "high-water VM work must not grow");
        }

        // The plans, first chunk and a resumed one, as the streams issue them.
        let mut by_item = work_receipt_read(vec!["item", "recipient"]);
        by_item.restrict_to_identities(&probes);
        let mut by_recipient = work_receipt_read(vec!["recipient", "item"]);
        by_recipient.restrict_to_keys(vec!["probe".to_owned()]);
        let mut since = work_receipt_read(vec!["seq", "item", "recipient"]);
        since.clauses.push("seq > ?".to_owned());
        since.params.push(Value::Integer(scale));
        let resume = |read: &KeysetRead| -> Vec<Value> {
            read.keys
                .iter()
                .map(|key| match *key {
                    "seq" => Value::Integer(scale * 2),
                    "recipient" => Value::Text("probe".into()),
                    _ => Value::Text(item(1)),
                })
                .collect()
        };
        let mut statements = Vec::new();
        for (read, index) in [
            (&by_item, "PRIMARY KEY"),
            (&by_recipient, "idx_work_receipts_recipient"),
            (&since, "idx_work_receipts_seq"),
        ] {
            for after in [None, Some(resume(read))] {
                let (sql, params) = read.chunk_sql(after.as_deref(), 256).expect("chunk");
                statements.push((sql, params, index));
            }
        }
        for (sql, index) in HIGH_WATER_COMPACT_SQL.iter().zip([
            "COVERING INDEX idx_work_receipts_seq",
            "INTEGER PRIMARY KEY",
        ]) {
            statements.push(((*sql).to_owned(), Vec::new(), index));
        }
        storage
            .conn
            .with_read(move |conn| {
                for (sql, params, index) in &statements {
                    let mut plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let plan = plan
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    eprintln!("RECEIPT_PLAN {plan:?} for {sql}");
                    assert!(
                        plan.iter()
                            .any(|detail| detail.starts_with("SEARCH") && detail.contains(index)),
                        "{index}: {plan:?}"
                    );
                    assert!(
                        !plan.iter().any(|detail| detail.starts_with("SCAN work_")
                            || detail.contains("TEMP B-TREE")),
                        "{plan:?}"
                    );
                }
                Ok(())
            })
            .await
            .expect("plans");
    }

    /// Execute the production aggregates, not an equivalent benchmark query.
    #[tokio::test]
    async fn high_water_statement_work_is_flat_across_retained_history() {
        let storage = store().await;
        storage.conn.with_conn(|conn| {
            fn measure(conn: &Connection) -> Result<Vec<(i64, i32, i32)>, SqliteError> {
                HIGH_WATER_SQL.iter().map(|sql| {
                    let mut statement = conn.prepare(sql)?;
                    let high = statement.query_row(("artifact", "history", "main"), |row| row.get(0))?;
                    Ok((high,
                        statement.get_status(rusqlite::StatementStatus::VmStep),
                        statement.get_status(rusqlite::StatementStatus::FullscanStep)))
                }).collect()
            }
            let mut costs = Vec::new();
            for count in [16, 256, 4096] {
                conn.execute_batch(&format!(
                    "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < {count})
                     INSERT OR IGNORE INTO nodes
                     (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start, snapshot_end)
                     SELECT 'artifact', 'history', 'main', 'n', 'code.Function', 'n', n, 10000+n FROM seq;
                     WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < {count})
                     INSERT OR IGNORE INTO edges
                     (scope_kind, artifact_id, branch, from_id, to_id, edge_family, algo_provenance,
                      confidence, confidence_tier, snapshot_start, snapshot_end)
                     SELECT 'artifact', 'history', 'main', 'a', 'b', 'depends_on', 'test', 1, 'extracted', n, 20000+n FROM seq;
                     WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < {count})
                     INSERT OR IGNORE INTO nodes
                     (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start, snapshot_end)
                     SELECT 'artifact', 'history', 'main', 'open' || n, 'code.Function', 'n', 30000+n, {open} FROM seq;
                     WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < {count})
                     INSERT OR IGNORE INTO edges
                     (scope_kind, artifact_id, branch, from_id, to_id, edge_family, algo_provenance,
                      confidence, confidence_tier, snapshot_start, snapshot_end)
                     SELECT 'artifact', 'history', 'main', 'open' || n, 'b', 'depends_on', 'test', 1, 'extracted', 30000+n, {open} FROM seq;",
                    open = hylla_model::axes::OPEN
                ))?;
                let measured = measure(conn)?;
                assert_eq!(measured[0].0, 30000 + count, "an open-end node counts at its start");
                assert_eq!(measured[1].0, 30000 + count, "an open-end edge counts at its start");
                eprintln!("high_water history={count} (endpoint,VmStep,FullscanStep)={measured:?}");
                costs.push(measured);
            }
            for (small, large) in costs[0].iter().zip(&costs[2]) {
                assert_eq!(small.1, large.1,
                    "production aggregate VM work must not grow with retained history");
                assert_eq!(large.2, 0, "no full table scan");
            }
            for (sql, index) in HIGH_WATER_SQL.iter().zip(["idx_nodes_high_water", "idx_edges_high_water"]) {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let plan = statement.query_map(("artifact", "history", "main"), |row| row.get::<_, String>(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                eprintln!("high_water plan={plan:?}");
                assert!(plan.iter().any(|detail| detail.contains(index)), "{plan:?}");
            }
            for (kind, id, branch) in [("artifact", "missing", "main"), ("artifact", "history", "other"), ("corpus", "history", "main")] {
                assert_eq!(scope_high_water(conn, kind, id, branch, hylla_storage::BoardFormat::Legacy, None)?, Snapshot::new(0));
            }
            Ok(())
        }).await.expect("measure production SQL");
    }

    /// The id read's statement differs from the row read's in the SELECT LIST
    /// AND NOWHERE ELSE, on the first chunk and on a resumed one. Stripping the
    /// exact projection off each and comparing the remainders proves both
    /// halves at once: nothing but `node_id` and the stream keys is selected
    /// (the prefix strips, so no other column precedes `FROM`), and the
    /// predicates plus their bound params are the row read's own — a substring
    /// hunt for column names could not say either, since `scope_kind = ?`
    /// carries `kind` in the WHERE clause.
    #[test]
    fn the_id_read_projects_only_the_id_column_under_the_row_read_predicates() {
        let q = NodeQuery {
            scope: Some(Scope::Artifact(artifact())),
            kinds: vec!["code.Function".into()],
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(7))),
            ..Default::default()
        };
        let id_read = node_keyset_read(Layout::NullOpen, &q, NODE_ID_COLUMN);
        let row_read = node_keyset_read(Layout::NullOpen, &q, NODE_COLUMNS);
        let keys = id_read.keys.join(", ");
        let resumed = [Value::Text("some/node".into())];

        for after in [None, Some(&resumed[..])] {
            let (id_sql, id_params) = id_read.chunk_sql(after, 5).expect("identity SQL");
            let (row_sql, row_params) = row_read.chunk_sql(after, 5).expect("row SQL");

            let id_tail = id_sql
                .strip_prefix(&format!("SELECT {NODE_ID_COLUMN}, {keys} FROM nodes"))
                .expect("the id read selects the id column and its keys, nothing else");
            let row_tail = row_sql
                .strip_prefix(&format!("SELECT {NODE_COLUMNS}, {keys} FROM nodes"))
                .expect("the row read selects the full column set");
            assert_eq!(
                id_tail, row_tail,
                "the id read must carry the row read's predicates and ordering verbatim"
            );
            assert_eq!(
                format!("{id_params:?}"),
                format!("{row_params:?}"),
                "the id read must bind the row read's params verbatim"
            );
        }
    }

    /// The id-only projection must survive TRAIT DISPATCH, not merely exist as
    /// an inherent fn. [`hylla_storage::Storage::node_ids`] ships a default that
    /// hydrates whole rows through `nodes` and throws the payload away, and that
    /// default answers with the same id set — so every contract assertion, and
    /// the sibling `node_ids_sql` guard above, stay green if this adapter's
    /// override is deleted. Only the statement the database was actually asked
    /// to run distinguishes the two bodies, so the oracle is the recorded
    /// statement, reached through `&dyn Storage`.
    #[tokio::test]
    async fn node_ids_through_the_trait_projects_only_the_id_column() {
        let storage = store().await;
        let artifact = artifact();
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 3, 1),
            ),
        )
        .await;

        let q = NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        };

        // Discard everything `apply` and `store` issued: the assertion is about
        // the read below and nothing else.
        let _ = take_issued_statements();

        let by_trait: &dyn hylla_storage::Storage = &storage;
        let ids = by_trait
            .node_ids(q)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .expect("id drain");
        assert_eq!(ids.len(), 3, "the read must reach real rows");

        let issued = take_issued_statements();
        assert_eq!(issued.len(), 1, "one read, one statement");
        let projection = issued[0]
            .strip_prefix("SELECT ")
            .and_then(|s| s.split_once(" FROM "))
            .expect("a SELECT over one table")
            .0;
        // Equality, never a substring: `NODE_COLUMNS` CONTAINS `node_id`, so a
        // containment check would pass on the hydrating default. A scoped HEAD
        // read keys on `node_id` alone, so that is the whole projection.
        assert_eq!(
            projection,
            format!("{NODE_ID_COLUMN}, node_id"),
            "trait-dispatched node_ids must project the id column, not {NODE_COLUMNS}"
        );
    }

    /// The graph reads differ from the row reads in the SELECT LIST AND
    /// NOWHERE ELSE, on a first chunk and a resumed one, for a pinned and a
    /// HEAD query, scoped and over every scope. Stripping the exact projection
    /// off each statement and comparing the rest proves both halves: no other
    /// column is selected, and the predicates, params and order are the row
    /// read's own.
    #[test]
    fn the_graph_reads_project_their_columns_under_the_row_read_predicates() {
        fn same_but_projection(graph: &KeysetRead, row: &KeysetRead, table: &str, case: &str) {
            let keys = row.keys.join(", ");
            let resumed: Vec<Value> = row
                .keys
                .iter()
                .map(|key| Value::Text(format!("resume-{key}")))
                .collect();
            for after in [None, Some(&resumed[..])] {
                let (graph_sql, graph_params) = graph.chunk_sql(after, 5).expect("graph SQL");
                let (row_sql, row_params) = row.chunk_sql(after, 5).expect("row SQL");
                let graph_tail = graph_sql
                    .strip_prefix(&format!("SELECT {}, {keys} FROM {table}", graph.projection))
                    .unwrap_or_else(|| panic!("{case}: the graph read selects more: {graph_sql}"));
                let row_tail = row_sql
                    .strip_prefix(&format!("SELECT {}, {keys} FROM {table}", row.projection))
                    .expect("the row read selects the full column set");
                assert_eq!(graph_tail, row_tail, "{case}: predicates and order differ");
                assert_eq!(
                    format!("{graph_params:?}"),
                    format!("{row_params:?}"),
                    "{case}: params differ"
                );
            }
        }
        let pinned = Some(SnapshotPredicate::at(Snapshot::new(7)));
        for (scope, snapshot) in [
            (Some(Scope::Artifact(artifact())), None),
            (Some(Scope::Artifact(artifact())), pinned),
            (None, None),
            (None, pinned),
        ] {
            let case = format!("{scope:?} at {snapshot:?}");
            let q = NodeQuery {
                scope: scope.clone(),
                kinds: vec!["code.Function".into()],
                snapshot,
                ..Default::default()
            };
            same_but_projection(
                &node_keyset_read(Layout::NullOpen, &q, GRAPH_NODE_COLUMNS),
                &node_keyset_read(Layout::NullOpen, &q, NODE_COLUMNS),
                "nodes",
                &case,
            );
            let q = EdgeQuery {
                scope,
                snapshot,
                ..Default::default()
            };
            same_but_projection(
                &graph_edge_keyset_read(Layout::NullOpen, &q),
                &edge_keyset_read(Layout::NullOpen, &q),
                "edges",
                &case,
            );
        }
    }

    /// Through `&dyn Storage`, the graph reads answer what the row reads give,
    /// projected, in the same order, on rows closed by a later band; they read
    /// no payload row; and the database is asked for the narrow columns, which
    /// is what tells this adapter's override from the trait's projecting
    /// default.
    #[tokio::test]
    async fn graph_reads_through_the_trait_match_the_row_reads_and_read_no_payload() {
        use futures::TryStreamExt;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let band1 = Snapshot::committed(1).expect("band 1").value();
        let band2 = Snapshot::committed(2).expect("band 2").value();
        let root = make_node(&artifact, "root", band1);
        let mut leaf = make_node(&artifact, "leaf", band1);
        leaf.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        });
        let mut changes = make_changeset(scope.clone(), vec![root, leaf]);
        changes.edges = vec![
            edge_between(&artifact, "root", "leaf", band1),
            Edge {
                edge_family: EdgeFamily::Contains,
                relation_kind: None,
                ..edge_between(&artifact, "root", "leaf", band1)
            },
        ];
        apply(&storage, changes).await;
        // Band 2 closes the enriched leaf's row with an unenriched successor.
        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "leaf", band2)]),
        )
        .await;

        let by_trait: &dyn hylla_storage::Storage = &storage;
        for (q_scope, snapshot) in [
            (Some(scope.clone()), None),
            (
                Some(scope.clone()),
                Some(SnapshotPredicate::at(Snapshot::new(band1))),
            ),
            (None, None),
        ] {
            let case = format!("{q_scope:?} at {snapshot:?}");
            let node_q = NodeQuery {
                scope: q_scope.clone(),
                snapshot,
                ..Default::default()
            };
            let edge_q = EdgeQuery {
                scope: q_scope,
                snapshot,
                ..Default::default()
            };
            let before = storage.reader_payload_row_count();
            let graph_nodes: Vec<GraphNodeRow> = by_trait
                .graph_nodes(node_q.clone())
                .try_collect()
                .await
                .expect("graph nodes");
            assert_eq!(
                storage.reader_payload_row_count(),
                before,
                "{case}: the graph node read counted payload rows"
            );
            let graph_edges: Vec<GraphEdgeRow> = by_trait
                .graph_edges(edge_q.clone())
                .try_collect()
                .await
                .expect("graph edges");
            let rows: Vec<Node> = by_trait.nodes(node_q).try_collect().await.expect("rows");
            let edges: Vec<Edge> = by_trait.edges(edge_q).try_collect().await.expect("edges");
            assert_eq!(rows.len(), 2, "{case}: the read must reach real rows");
            assert_eq!(edges.len(), 2, "{case}: the read must reach real edges");
            let projected_nodes: Vec<GraphNodeRow> = rows
                .into_iter()
                .map(|node| GraphNodeRow {
                    enriched: node.enrichment.is_some(),
                    kind: node.core.kind.to_string(),
                    name: node.core.name.to_string(),
                    id: node.core.id,
                })
                .collect();
            let projected_edges: Vec<GraphEdgeRow> = edges
                .into_iter()
                .map(|edge| GraphEdgeRow {
                    from: edge.from,
                    to: edge.to,
                    edge_family: edge.edge_family,
                    relation_kind: edge.relation_kind.map(|verb| verb.to_string()),
                })
                .collect();
            assert_eq!(graph_nodes, projected_nodes, "{case}");
            assert_eq!(graph_edges, projected_edges, "{case}");
        }
        let at_band1: Vec<GraphNodeRow> = by_trait
            .graph_nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::new(band1))),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("pinned graph nodes");
        assert!(
            at_band1.iter().any(|node| node.enriched),
            "the band-1 pin sees the closed, enriched leaf row"
        );

        let _ = take_issued_statements();
        let _: Vec<GraphNodeRow> = by_trait
            .graph_nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("graph nodes");
        let _: Vec<GraphEdgeRow> = by_trait
            .graph_edges(EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("graph edges");
        let issued = take_issued_statements();
        let projections: Vec<&str> = issued
            .iter()
            .map(|sql| {
                sql.strip_prefix("SELECT ")
                    .and_then(|s| s.split_once(" FROM "))
                    .expect("a SELECT over one table")
                    .0
            })
            .collect();
        assert_eq!(
            projections,
            vec![
                format!("{GRAPH_NODE_COLUMNS}, node_id"),
                format!("{GRAPH_EDGE_COLUMNS}, from_id, to_id, edge_family, relation_kind"),
            ],
            "trait-dispatched graph reads must ask for the narrow columns"
        );
    }

    /// The graph reads decode and check only the columns they select. A row
    /// broken in a column they do not take (a node's locator, an edge's
    /// confidence tier) still answers there, while the full reads refuse it:
    /// the difference is the narrow read's contract, held here on purpose.
    #[tokio::test]
    async fn graph_reads_answer_a_row_broken_only_in_a_column_they_do_not_read() {
        use futures::TryStreamExt;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut changes = make_changeset(
            scope.clone(),
            vec![
                make_node(&artifact, "root", 1),
                make_node(&artifact, "leaf", 1),
            ],
        );
        changes.edges = vec![edge_between(&artifact, "root", "leaf", 1)];
        apply(&storage, changes).await;
        storage
            .conn
            .execute("UPDATE nodes SET locator_json = '{'", ())
            .await
            .expect("break every node's locator");
        storage
            .conn
            .execute("UPDATE edges SET confidence_tier = 'NOT_A_TIER'", ())
            .await
            .expect("break every edge's tier");

        let by_trait: &dyn hylla_storage::Storage = &storage;
        let node_q = NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let edge_q = EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        };
        let graph_nodes: Vec<GraphNodeRow> = by_trait
            .graph_nodes(node_q.clone())
            .try_collect()
            .await
            .expect("the graph node read takes no locator");
        assert_eq!(graph_nodes.len(), 2);
        let graph_edges: Vec<GraphEdgeRow> = by_trait
            .graph_edges(edge_q.clone())
            .try_collect()
            .await
            .expect("the graph edge read takes no confidence tier");
        assert_eq!(graph_edges.len(), 1);

        let rows: Result<Vec<Node>, _> = by_trait.nodes(node_q).try_collect().await;
        assert!(
            rows.is_err(),
            "the full node read must refuse the broken locator: {rows:?}"
        );
        let edges: Result<Vec<Edge>, _> = by_trait.edges(edge_q).try_collect().await;
        assert!(
            edges.is_err(),
            "the full edge read must refuse the broken tier: {edges:?}"
        );
    }

    #[tokio::test]
    async fn payload_observer_counts_identity_buffered_and_page_lookahead_rows() {
        use futures::TryStreamExt;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        apply(
            &storage,
            make_changeset(scope.clone(), make_many_nodes(&artifact, 3, 1)),
        )
        .await;
        let q = NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let before = storage.reader_payload_row_count();
        let ids: Vec<_> = storage
            .node_ids(q.clone())
            .try_collect()
            .await
            .expect("ids");
        assert_eq!(ids.len(), 3);
        assert_eq!(
            storage.reader_payload_row_count(),
            before,
            "id projection reads no payload"
        );
        storage
            .get_node(&scope, &ids[0])
            .await
            .expect("identity read");
        assert_eq!(storage.reader_payload_row_count(), before + 1);
        let mut stream = storage.nodes(q.clone());
        assert!(stream.try_next().await.expect("first row").is_some());
        drop(stream);
        assert_eq!(
            storage.reader_payload_row_count(),
            before + 4,
            "buffered rows count before being yielded"
        );
        let page = storage
            .nodes_page(q.clone(), NonZeroU32::new(1).expect("one"), None)
            .await
            .expect("page");
        assert!(page.truncated);
        assert_eq!(
            storage.reader_payload_row_count(),
            before + 6,
            "page lookahead counts"
        );
        let rows: Vec<_> = storage.nodes(q).try_collect().await.expect("whole drain");
        assert_eq!(rows.len(), 3);
        assert_eq!(
            storage.clone().reader_payload_row_count(),
            before + 9,
            "clones share observations"
        );
    }

    #[tokio::test]
    async fn get_node_on_missing_row_returns_typed_not_found() {
        let storage = store().await;
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("nope").build();
        let err = storage
            .get_node(&Scope::Artifact(artifact), &id)
            .await
            .unwrap_err();
        assert!(matches!(err, SqliteError::NodeNotFound { .. }));
    }

    #[tokio::test]
    async fn get_node_round_trips_a_written_node() {
        let storage = store().await;
        let artifact = artifact();
        let node = make_node(&artifact, "thing", 1);
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), vec![node.clone()]),
        )
        .await;

        let got = storage
            .get_node(&node.core.scope, &node.core.id)
            .await
            .expect("get_node");
        assert_eq!(got, node);
    }

    /// E4C-0 AC(a): `embedding_rejected` round-trips through REAL apply()/read,
    /// BOTH the `false` default AND a set-`true`. The `true` half is the
    /// previously-missing `row_to_node` hydration — before it, the column was
    /// written but reads returned the field's construction default, so a stored
    /// `true` was invisible (the queryable-reject flag would silently
    /// read `false`). Two distinct identities in one store prove the read is
    /// per-row, not a constant.
    #[tokio::test]
    async fn embedding_rejected_round_trips_false_default_and_set_true() {
        let storage = store().await;
        let artifact = artifact();

        // Default node: `embedding_rejected` false (make_node leaves it default).
        let embedded = make_node(&artifact, "embedded", 1);
        assert!(
            !embedded.core.embedding_rejected,
            "fixture default is false (embedded / not-yet-attempted)"
        );

        // Over-cap-rejected node: flip the flag true.
        let mut rejected = make_node(&artifact, "rejected", 1);
        rejected.core.embedding_rejected = true;

        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![embedded.clone(), rejected.clone()],
            ),
        )
        .await;

        // The false default reads back false.
        let got_embedded = storage
            .get_node(&embedded.core.scope, &embedded.core.id)
            .await
            .expect("get embedded");
        assert!(
            !got_embedded.core.embedding_rejected,
            "false default hydrates false"
        );
        assert_eq!(got_embedded, embedded, "full node round-trips");

        // The set-true reads back TRUE — the reads.rs hydration this unit adds.
        let got_rejected = storage
            .get_node(&rejected.core.scope, &rejected.core.id)
            .await
            .expect("get rejected");
        assert!(
            got_rejected.core.embedding_rejected,
            "stored true hydrates true (was invisible before row_to_node hydration)"
        );
        assert_eq!(got_rejected, rejected, "full node round-trips");
    }

    /// A node's calls outside the graph round-trip through apply and read,
    /// and a node with none reads back with none.
    #[tokio::test]
    async fn external_calls_round_trip_through_apply_and_read() {
        let storage = store().await;
        let artifact = artifact();
        let plain = make_node(&artifact, "plain", 1);
        let mut caller = make_node(&artifact, "caller", 1);
        caller.core.external_calls = vec![
            hylla_model::ExternalCall {
                name: "len".into(),
                detail: String::new(),
                path: "/toolchain/core/src/str/mod.rs".into(),
                line: 150,
                character: 17,
            },
            hylla_model::ExternalCall {
                name: "trim".into(),
                detail: "pub fn trim(&self) -> &str".into(),
                path: "/toolchain/core/src/str/mod.rs".into(),
                line: 2105,
                character: 11,
            },
        ];
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![plain.clone(), caller.clone()],
            ),
        )
        .await;
        for node in [plain, caller] {
            let got = storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .expect("get_node");
            assert_eq!(got, node);
        }
    }

    /// A node's split label round-trips through apply and
    /// both read paths, and a node with none reads back with none; the
    /// artifact row carries its own label through upsert, get and list.
    #[tokio::test]
    async fn split_labels_round_trip_on_nodes_and_on_the_artifact() {
        let storage = store().await;
        let artifact = artifact();
        let label = hylla_model::SplitLabel {
            label: "plain-text".into(),
            splitter_version: 1,
            size_chars: 800,
        };
        let plain = make_node(&artifact, "plain", 1);
        let mut labelled = make_node(&artifact, "chunk", 1);
        labelled.core.split_label = Some(label.clone());
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![plain.clone(), labelled.clone()],
            ),
        )
        .await;
        for node in [&plain, &labelled] {
            let got = storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .expect("get_node");
            assert_eq!(&got, node);
        }
        let streamed: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("node row"))
            .collect()
            .await;
        assert!(
            streamed
                .iter()
                .any(|n| n.core.id == labelled.core.id && n.core.split_label == Some(label.clone())),
            "the stream read drops the label: {streamed:?}"
        );

        let meta = hylla_storage::ArtifactMeta {
            display_name: "labelled".into(),
            latest_version: hylla_model::Snapshot::committed(1).expect("committed"),
            split_label: Some(label.clone()),
            structural_only: false,
        };
        storage
            .upsert_artifact(&artifact, &meta)
            .await
            .expect("upsert artifact");
        assert_eq!(storage.get_artifact(&artifact).await.expect("get"), meta);
        let listed = storage.list_artifacts().await.expect("list");
        assert!(listed.contains(&(artifact.clone(), meta)), "{listed:?}");
    }

    /// The structural-only label round-trips on a node through
    /// apply and both read paths, and on the artifact through upsert, get and
    /// list; an unlabelled node beside it reads back unlabelled.
    #[tokio::test]
    async fn structural_only_labels_round_trip_on_nodes_and_on_the_artifact() {
        let storage = store().await;
        let artifact = artifact();
        let embedded = make_node(&artifact, "embedded", 1);
        let mut labelled = make_node(&artifact, "labelled", 1);
        labelled.core.structural_only = true;
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![embedded.clone(), labelled.clone()],
            ),
        )
        .await;
        for node in [&embedded, &labelled] {
            let got = storage
                .get_node(&node.core.scope, &node.core.id)
                .await
                .expect("get_node");
            assert_eq!(&got, node);
        }
        let streamed: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("node row"))
            .collect()
            .await;
        let flags: Vec<(String, bool)> = streamed
            .iter()
            .map(|n| (n.core.id.as_str().to_owned(), n.core.structural_only))
            .collect();
        assert!(
            flags.contains(&(labelled.core.id.as_str().to_owned(), true))
                && flags.contains(&(embedded.core.id.as_str().to_owned(), false)),
            "the stream read lost a label: {flags:?}"
        );

        let meta = hylla_storage::ArtifactMeta {
            display_name: "structural".into(),
            latest_version: hylla_model::Snapshot::committed(1).expect("committed"),
            split_label: None,
            structural_only: true,
        };
        storage
            .upsert_artifact(&artifact, &meta)
            .await
            .expect("upsert artifact");
        assert_eq!(storage.get_artifact(&artifact).await.expect("get"), meta);
        let listed = storage.list_artifacts().await.expect("list");
        assert!(listed.contains(&(artifact.clone(), meta)), "{listed:?}");
    }

    /// A stored flag no writer makes fails loud instead of reading as either
    /// answer.
    #[test]
    fn a_structural_only_value_other_than_zero_or_one_is_corrupt() {
        assert!(!structural_only_from(0).expect("0"));
        assert!(structural_only_from(1).expect("1"));
        assert!(matches!(
            structural_only_from(2),
            Err(SqliteError::CorruptRow(_))
        ));
    }

    /// The acceptance test this unit exists for: a fixture well over 100
    /// nodes, drained by the UNLIMITED stream with no `first:100`-shaped cap
    /// anywhere — every row comes back.
    #[tokio::test]
    async fn unlimited_stream_fully_drains_a_fixture_over_one_hundred_nodes() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = make_many_nodes(&artifact, 137, 1);
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), nodes.clone()),
        )
        .await;

        let mut seen: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;

        seen.sort_by(|a, b| a.core.id.as_str().cmp(b.core.id.as_str()));
        let mut expected = nodes;
        expected.sort_by(|a, b| a.core.id.as_str().cmp(b.core.id.as_str()));

        assert_eq!(seen.len(), 137);
        assert_eq!(seen, expected);
    }

    /// The GDD intersection-re-ingest read: a `file_path` filter returns
    /// EVERY open node whose locator points at that file, and no node from a
    /// sibling file — the "pull the whole file's nodes to refresh their drift
    /// hashes" query.
    #[tokio::test]
    async fn file_path_filter_selects_only_that_files_nodes() {
        use hylla_model::{HashHex, Locator, NodeCore, NodeIdBuilder};

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let with_file = |seg: &str, path: &str| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: seg.into(),
                locator: Some(Locator {
                    file_path: path.into(),
                    start_byte: 0,
                    end_byte: 1,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 1,
                    region_hash: HashHex::parse("0000000000000001").unwrap(),
                    file_raw_hash: HashHex::parse("0000000000000002").unwrap(),
                    file_norm_hash: HashHex::parse("0000000000000003").unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };

        apply(
            &storage,
            make_changeset(
                scope.clone(),
                vec![
                    with_file("a.go/x", "a.go"),
                    with_file("a.go/y", "a.go"),
                    with_file("b.go/z", "b.go"),
                ],
            ),
        )
        .await;

        let hits: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope),
                file_path: Some("a.go".into()),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;

        assert_eq!(hits.len(), 2, "only a.go's two nodes");
        assert!(
            hits.iter()
                .all(|n| n.core.locator.as_ref().unwrap().file_path.as_str() == "a.go")
        );
    }

    #[tokio::test]
    async fn pinned_file_read_seeks_open_and_closed_rows() {
        use hylla_test_support::fixtures::make_located_node;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let pin = Snapshot::committed(1).unwrap();
        let old = make_located_node(&artifact, "changed", pin.value(), "1111111111111111");
        let kept = make_located_node(&artifact, "kept", pin.value(), "2222222222222222");
        apply(
            &storage,
            make_changeset(scope.clone(), vec![old.clone(), kept]),
        )
        .await;
        let mut changed = old;
        changed.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        changed.core.content = Some("replacement".into());
        changed.core.locator.as_mut().unwrap().region_hash =
            hylla_model::HashHex::parse("3333333333333333").unwrap();
        apply(&storage, make_changeset(scope.clone(), vec![changed])).await;
        let query = NodeQuery {
            scope: Some(scope),
            file_path: Some("src/lib.rs".into()),
            snapshot: Some(SnapshotPredicate::At(pin)),
            ..Default::default()
        };
        let contents: Vec<_> = storage
            .nodes(query.clone())
            .map(|row| row.unwrap().core.content.unwrap())
            .collect()
            .await;
        assert_eq!(contents, ["changed", "kept"]);

        let read = node_keyset_read(storage.layout(), &query, NODE_COLUMNS);
        let (sql, params) = read.chunk_sql(None, 256).unwrap();
        let plan = storage
            .conn
            .with_read(move |conn| {
                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(SqliteError::from)
            })
            .await
            .unwrap();
        for (index, seek) in [
            ("idx_nodes_open_by_file", "file_path=?"),
            ("idx_nodes_closed", "snapshot_end>?"),
        ] {
            assert!(
                plan.iter().any(|s| s.contains(index) && s.contains(seek)),
                "expected {index} seek: {plan:?}"
            );
        }
    }

    #[tokio::test]
    async fn pinned_file_read_keeps_working_closes_without_scanning_committed_history() {
        use hylla_test_support::fixtures::make_located_node;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let pin = Snapshot::committed(20).unwrap();
        let mut rows = Vec::new();
        for name in ["kept", "replaced"] {
            let mut row = make_located_node(&artifact, name, c1.value(), "1111111111111111");
            row.version.snapshot_end = Some(Snapshot::working(1, 1).unwrap());
            rows.push(row);
        }
        storage
            .seed_raw(make_changeset(scope.clone(), rows))
            .await
            .unwrap();
        let mut replacement =
            make_located_node(&artifact, "replaced", c2.value(), "2222222222222222");
        replacement.core.content = Some("new".into());
        storage
            .seed_raw(make_changeset(scope.clone(), vec![replacement]))
            .await
            .unwrap();
        let query = NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some("src/lib.rs".into()),
            snapshot: Some(SnapshotPredicate::At(pin)),
            ..Default::default()
        };
        let mut costs = Vec::new();
        for count in [0, 1000] {
            if count > 0 {
                let mut history = make_many_nodes(&artifact, count, c1.value());
                for row in &mut history {
                    row.version.snapshot_end = Some(c2);
                }
                storage
                    .seed_raw(make_changeset(scope.clone(), history))
                    .await
                    .unwrap();
            }
            let contents: Vec<_> = storage
                .nodes(query.clone())
                .map(|row| row.unwrap().core.content.unwrap())
                .collect()
                .await;
            assert_eq!(contents, ["kept", "new"]);
            let (sql, params) = node_keyset_read(storage.layout(), &query, NODE_COLUMNS)
                .chunk_sql(None, 256)
                .unwrap();
            let steps = storage
                .conn
                .with_read(move |conn| {
                    let mut statement = conn.prepare(&sql)?;
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    while rows.next()?.is_some() {}
                    drop(rows);
                    Ok(statement.get_status(rusqlite::StatementStatus::VmStep))
                })
                .await
                .unwrap();
            costs.push(steps);
        }
        assert!(costs[1] < costs[0] * 2, "VM steps: {costs:?}");
    }

    #[tokio::test]
    async fn nodes_page_honors_limit_and_reports_truncated() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = make_many_nodes(&artifact, 10, 1);
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), nodes),
        )
        .await;

        let q = NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        };
        let page = storage
            .nodes_page(q.clone(), NonZeroU32::new(4).unwrap(), None)
            .await
            .expect("page 1");
        assert_eq!(page.items.len(), 4);
        assert!(page.truncated);
        let cursor = page.next_cursor.expect("cursor present");

        let page2 = storage
            .nodes_page(q.clone(), NonZeroU32::new(4).unwrap(), Some(cursor))
            .await
            .expect("page 2");
        assert_eq!(page2.items.len(), 4);
        assert!(page2.truncated);

        let page3 = storage
            .nodes_page(q, NonZeroU32::new(4).unwrap(), page2.next_cursor)
            .await
            .expect("page 3");
        assert_eq!(page3.items.len(), 2);
        assert!(!page3.truncated);
        assert_eq!(page3.next_cursor, None);
    }

    #[tokio::test]
    async fn pending_request_ids_exclude_ordinary_questions_without_payload_mapping() {
        use futures::TryStreamExt;

        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut request = make_node(&artifact, "question/request", 1);
        request.core.kind = "work.question".into();
        request.core.content =
            Some(serde_json::json!({"settings_approval": {"state": "request"}}).to_string());
        let mut ordinary = make_node(&artifact, "question/ordinary", 1);
        ordinary.core.kind = "work.question".into();
        ordinary.core.content = Some("{}".into());
        // Another kind holding the same payload, and a request under another id prefix,
        // which a read walking one id range would lose with no error.
        let mut impostor = make_node(&artifact, "question/not-a-question", 1);
        impostor.core.content = request.core.content.clone();
        let mut elsewhere = make_node(&artifact, "questions/elsewhere", 1);
        elsewhere.core.kind = "work.question".into();
        elsewhere.core.content = request.core.content.clone();
        apply(
            &storage,
            make_changeset(
                scope.clone(),
                vec![request.clone(), ordinary, impostor, elsewhere.clone()],
            ),
        )
        .await;
        let mut foreign_artifact = artifact.clone();
        foreign_artifact.branch = "other".into();
        let mut foreign = make_node(&foreign_artifact, "question/foreign-request", 1);
        foreign.core.kind = "work.question".into();
        foreign.core.content = request.core.content.clone();
        apply(
            &storage,
            make_changeset(Scope::Artifact(foreign_artifact), vec![foreign]),
        )
        .await;
        let mut unrelated = edge_between(&artifact, "question/ordinary", "question/request", 1);
        unrelated.relation_kind = Some("on".into());
        let mut edge_changes = make_changeset(scope.clone(), Vec::new());
        edge_changes.edges.push(unrelated);
        apply(&storage, edge_changes).await;
        let before = storage.reader_payload_row_count();
        let port: &dyn hylla_storage::Storage = &storage;
        let ids: Vec<_> = port
            .work_pending_request_ids(scope.clone(), Snapshot::new(1))
            .try_collect()
            .await
            .expect("pending request ids");
        assert_eq!(
            ids,
            vec![request.core.id.clone(), elsewhere.core.id.clone()]
        );
        assert_eq!(storage.reader_payload_row_count(), before);
        let mut later = make_node(&artifact, "question/later-request", 2);
        later.core.kind = "work.question".into();
        later.core.content = request.core.content.clone();
        apply(&storage, make_changeset(scope.clone(), vec![later.clone()])).await;
        let before = storage.reader_payload_row_count();
        let old: Vec<_> = port
            .work_pending_request_ids(scope.clone(), Snapshot::new(1))
            .try_collect()
            .await
            .expect("old pin");
        assert_eq!(
            old,
            vec![request.core.id.clone(), elsewhere.core.id.clone()]
        );
        let current: Vec<_> = port
            .work_pending_request_ids(scope, Snapshot::new(2))
            .try_collect()
            .await
            .expect("later pin");
        let mut expected = vec![
            request.core.id.clone(),
            later.core.id.clone(),
            elsewhere.core.id.clone(),
        ];
        expected.sort();
        assert_eq!(current, expected);
        assert_eq!(storage.reader_payload_row_count(), before);
        let mut answer = edge_between(&artifact, "question/ordinary", "question/request", 2);
        answer.relation_kind = Some("answers".into());
        answer.version = answer
            .version
            .close(Snapshot::new(3))
            .expect("answer closes");
        let mut changes = make_changeset(Scope::Artifact(artifact.clone()), Vec::new());
        changes.edges.push(answer);
        apply(&storage, changes).await;
        let mut foreign_answer =
            edge_between(&artifact, "question/ordinary", "question/later-request", 1);
        foreign_answer.relation_kind = Some("answers".into());
        let mut foreign_scope = artifact.clone();
        foreign_scope.branch = "foreign-edge".into();
        foreign_answer.scope = Scope::Artifact(foreign_scope.clone());
        let mut foreign_changes = make_changeset(Scope::Artifact(foreign_scope), Vec::new());
        foreign_changes.edges.push(foreign_answer);
        apply(&storage, foreign_changes).await;
        for (pin, mut expected) in [
            (1, vec![request.core.id.clone()]),
            (2, vec![later.core.id.clone()]),
            (3, vec![request.core.id.clone(), later.core.id.clone()]),
        ] {
            expected.push(elsewhere.core.id.clone());
            expected.sort();
            let actual: Vec<_> = port
                .work_pending_request_ids(Scope::Artifact(artifact.clone()), Snapshot::new(pin))
                .try_collect()
                .await
                .expect("pinned answer membership");
            assert_eq!(actual, expected, "pin {pin}");
        }
    }

    #[tokio::test]
    async fn removal_projection_returns_exact_nonempty_records_through_both_ports() {
        fn committed(version: i64) -> Snapshot {
            Snapshot::committed(version).expect("committed fixture pin")
        }
        let make_node = |artifact: &ArtifactRef, key: &str, version| {
            make_node(artifact, key, committed(version).value())
        };
        let edge_between = |artifact: &ArtifactRef, from: &str, to: &str, version| {
            edge_between(artifact, from, to, committed(version).value())
        };
        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let card = make_node(&artifact, "removal-card", 1);
        let mut nodes = vec![card.clone()];
        let mut edges = Vec::new();
        for (key, removed) in [
            ("a", serde_json::json!(["builder", "reviewer"])),
            ("b", serde_json::json!([])),
            ("c", serde_json::json!(["planner"])),
        ] {
            let mut node = make_node(&artifact, key, 1);
            node.core.kind = "work.comment".into();
            node.core.content = Some(
                serde_json::json!({
                    "change": {"action": "recipients", "removed": removed}
                })
                .to_string(),
            );
            nodes.push(node);
            let mut edge = edge_between(&artifact, key, "removal-card", 1);
            edge.relation_kind = Some("on".into());
            edges.push(edge);
        }
        let mut ordinary = make_node(&artifact, "ordinary-removal-control", 1);
        ordinary.core.kind = "work.comment".into();
        ordinary.core.content = Some(
            serde_json::json!({
                "change": {"action": "moved", "removed": ["not-a-removal"]}
            })
            .to_string(),
        );
        let mut ordinary_on =
            edge_between(&artifact, "ordinary-removal-control", "removal-card", 1);
        ordinary_on.relation_kind = Some("on".into());
        nodes.push(ordinary);
        edges.push(ordinary_on);
        let mut later = make_node(&artifact, "later-removal", 2);
        later.core.kind = "work.comment".into();
        later.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["later"]}
            })
            .to_string(),
        );
        let mut closed = make_node(&artifact, "closed-removal", 1);
        closed.core.kind = "work.comment".into();
        closed.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["closed"]}
            })
            .to_string(),
        );
        let mut closed_edge = edge_between(&artifact, "closed-removal", "removal-card", 1);
        closed_edge.relation_kind = Some("on".into());
        closed_edge.version = closed_edge
            .version
            .close(committed(2))
            .expect("closed ownership");
        let mut node_only = make_node(&artifact, "node-only-removal", 1);
        node_only.core.kind = "work.comment".into();
        node_only.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["node-only"]}
            })
            .to_string(),
        );
        node_only.version = node_only.version.close(committed(2)).expect("closed node");
        let mut node_only_edge = edge_between(&artifact, "node-only-removal", "removal-card", 1);
        node_only_edge.relation_kind = Some("on".into());
        let mut question = make_node(&artifact, "removal-question", 1);
        question.core.kind = "work.question".into();
        question.core.content = Some("{}".into());
        let mut answer = make_node(&artifact, "z-answer", 1);
        answer.core.kind = "work.answer".into();
        answer.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["answer-recipient"]}
            })
            .to_string(),
        );
        let mut question_on = edge_between(&artifact, "removal-question", "removal-card", 1);
        question_on.relation_kind = Some("on".into());
        let mut answer_on = edge_between(&artifact, "z-answer", "removal-question", 1);
        answer_on.relation_kind = Some("answers".into());
        nodes.extend([later, closed, node_only, question, answer]);
        edges.extend([closed_edge, node_only_edge, question_on, answer_on]);
        let mut later_edge = edge_between(&artifact, "later-removal", "removal-card", 2);
        later_edge.relation_kind = Some("on".into());
        edges.push(later_edge);
        let other_card = make_node(&artifact, "other-removal-card", 1);
        let mut unrelated = make_node(&artifact, "unrelated-removal", 1);
        unrelated.core.kind = "work.comment".into();
        unrelated.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["unrelated"]}
            })
            .to_string(),
        );
        let mut unrelated_on =
            edge_between(&artifact, "unrelated-removal", "other-removal-card", 1);
        unrelated_on.relation_kind = Some("on".into());
        nodes.extend([other_card, unrelated]);
        edges.push(unrelated_on);
        for index in 0..8192 {
            let key = format!("removal-history-{index:05}");
            let mut node = make_node(&artifact, &key, 1);
            node.core.kind = "work.comment".into();
            node.core.content = Some(
                serde_json::json!({
                    "change": {"action": "recipients", "removed": [key]}
                })
                .to_string(),
            );
            node.version = node.version.close(committed(2)).expect("history node");
            let mut edge = edge_between(&artifact, &key, "other-removal-card", 1);
            edge.relation_kind = Some("on".into());
            edge.version = edge.version.close(committed(2)).expect("history edge");
            nodes.push(node);
            edges.push(edge);
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        apply(&storage, changes).await;
        let mut foreign_nodes = artifact.clone();
        foreign_nodes.branch = "removal-node-other".into();
        let mut foreign_node = make_node(&foreign_nodes, "foreign-removal", 1);
        foreign_node.core.kind = "work.comment".into();
        foreign_node.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": ["foreign-node"]}
            })
            .to_string(),
        );
        let mut cross_on = edge_between(&artifact, "a", "removal-card", 1);
        cross_on.from = foreign_node.core.id.clone();
        cross_on.relation_kind = Some("on".into());
        apply(
            &storage,
            make_changeset(Scope::Artifact(foreign_nodes), vec![foreign_node]),
        )
        .await;
        let mut local_cross = make_changeset(scope.clone(), Vec::new());
        local_cross.edges.push(cross_on);
        apply(&storage, local_cross).await;
        let mut foreign_scope = artifact.clone();
        foreign_scope.branch = "removal-edge-other".into();
        let mut foreign_on = edge_between(&artifact, "unrelated-removal", "removal-card", 1);
        foreign_on.scope = Scope::Artifact(foreign_scope.clone());
        foreign_on.relation_kind = Some("on".into());
        let mut foreign_changes = make_changeset(Scope::Artifact(foreign_scope), Vec::new());
        foreign_changes.edges.push(foreign_on);
        apply(&storage, foreign_changes).await;
        let expected = vec![
            vec!["builder".to_owned(), "reviewer".to_owned()],
            vec!["planner".to_owned()],
            vec!["closed".to_owned()],
            vec!["node-only".to_owned()],
            vec!["answer-recipient".to_owned()],
        ];
        let before = storage.reader_payload_row_count();
        assert_eq!(
            storage
                .work_recipient_removals(&Scope::Corpus, &card.core.id, committed(1))
                .await
                .expect("wrong scope"),
            Vec::<Vec<String>>::new()
        );
        assert_eq!(
            storage
                .work_recipient_removals(&scope, &card.core.id, committed(1))
                .await
                .expect("concrete removals"),
            expected
        );
        let port: &dyn hylla_storage::Storage = &storage;
        assert_eq!(
            port.work_recipient_removals(&scope, &card.core.id, committed(1))
                .await
                .expect("trait removals"),
            expected
        );
        assert_eq!(
            port.work_recipient_removals(&scope, &card.core.id, committed(2))
                .await
                .expect("after closure"),
            vec![
                vec!["builder".to_owned(), "reviewer".to_owned()],
                vec!["planner".to_owned()],
                vec!["answer-recipient".to_owned()],
                vec!["later".to_owned()],
            ]
        );
        assert_eq!(
            storage
                .work_recipient_removals(&scope, &card.core.id, committed(0))
                .await
                .expect("before creation"),
            Vec::<Vec<String>>::new()
        );
        assert_eq!(storage.reader_payload_row_count(), before);
        for (pin, expected_rows) in [(1, 6), (2, 5)] {
            let (sql, params) = SqliteStorage::work_recipient_removals_query(
                Layout::NullOpen,
                &scope,
                &card.core.id,
                committed(pin),
            );
            let (plan, count, steps) = storage
                .conn
                .with_read(move |conn| {
                    let plan = conn
                        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut statement = conn.prepare(&sql)?;
                    let mut count = 0;
                    {
                        let mut rows =
                            statement.query(rusqlite::params_from_iter(params.iter()))?;
                        while rows.next()?.is_some() {
                            count += 1;
                        }
                    }
                    Ok((
                        plan,
                        count,
                        statement.get_status(rusqlite::StatementStatus::VmStep),
                    ))
                })
                .await
                .expect("production removal query");
            assert_eq!(count, expected_rows, "pin {pin}");
            assert!(plan.iter().any(|step| step == "MATERIALIZE e"), "{plan:?}");
            assert!(
                plan.iter()
                    .any(|step| step.contains("answer") && step.contains("INDEX")),
                "answer lookup must seek the shared edge relation: {plan:?}"
            );
            eprintln!("removal history pin={pin} rows={count} vm_steps={steps} plan={plan:?}");
            assert!(steps < 2_000_000, "pin {pin} used {steps} VM steps");
        }
    }

    #[tokio::test]
    async fn removal_projection_refuses_malformed_lists() {
        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let card = make_node(&artifact, "malformed-card", 1);
        let mut removal = make_node(&artifact, "malformed-removal", 1);
        removal.core.kind = "work.comment".into();
        removal.core.content = Some(
            serde_json::json!({
                "change": {"action": "recipients", "removed": [7]}
            })
            .to_string(),
        );
        let mut edge = edge_between(&artifact, "malformed-removal", "malformed-card", 1);
        edge.relation_kind = Some("on".into());
        let mut changes = make_changeset(scope.clone(), vec![card.clone(), removal]);
        changes.edges.push(edge);
        apply(&storage, changes).await;
        let port: &dyn hylla_storage::Storage = &storage;
        assert!(
            port.work_recipient_removals(&scope, &card.core.id, Snapshot::new(1))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn compact_card_facts_preserve_text_and_refuse_wrong_field_types() {
        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut node = make_node(&artifact, "card", 1);
        node.core.kind = "work.card".into();
        node.core.content =
            Some(serde_json::json!({"column": "to\u{0}do", "pinned": true}).to_string());
        apply(&storage, make_changeset(scope.clone(), vec![node.clone()])).await;
        let mut foreign_artifact = artifact.clone();
        foreign_artifact.branch = "facts-other".into();
        let mut foreign = make_node(&foreign_artifact, "foreign-card", 1);
        foreign.core.kind = "work.card".into();
        foreign.core.content = Some(serde_json::json!({"column": "other"}).to_string());
        apply(
            &storage,
            make_changeset(Scope::Artifact(foreign_artifact), vec![foreign]),
        )
        .await;
        let mut revised = node.clone();
        revised.version = SnapshotWindow::open(Snapshot::new(2));
        revised.core.content = Some(
            serde_json::json!({
                "column": "doing", "archived": true, "pinned": false
            })
            .to_string(),
        );
        apply(&storage, make_changeset(scope.clone(), vec![revised])).await;
        let mut activity = make_node(&artifact, "facts-activity", 3);
        activity.core.kind = "work.comment".into();
        activity.core.content = Some("{}".into());
        let mut on = edge_between(&artifact, "facts-activity", "card", 3);
        on.relation_kind = Some("on".into());
        on.version = on
            .version
            .close(Snapshot::new(4))
            .expect("closed activity edge");
        let mut activity_changes = make_changeset(scope.clone(), vec![activity]);
        activity_changes.edges.push(on);
        apply(&storage, activity_changes).await;
        let mut future = make_node(&artifact, "future-card", 2);
        future.core.kind = "work.card".into();
        future.core.content = Some(serde_json::json!({"column": "future"}).to_string());
        apply(&storage, make_changeset(scope.clone(), vec![future])).await;
        let mut foreign_scope = artifact.clone();
        foreign_scope.branch = "facts-edge-other".into();
        let mut foreign_on = edge_between(&artifact, "facts-activity", "card", 3);
        foreign_on.scope = Scope::Artifact(foreign_scope.clone());
        foreign_on.relation_kind = Some("on".into());
        let mut foreign_changes = make_changeset(Scope::Artifact(foreign_scope), Vec::new());
        foreign_changes.edges.push(foreign_on);
        apply(&storage, foreign_changes).await;
        let facts = every_card(&storage, &scope, Snapshot::new(1))
            .await
            .expect("text facts");
        let port: &dyn hylla_storage::Storage = &storage;
        let every = hylla_storage::WorkCardSelection::IdsStarting(String::new());
        let forwarded = port
            .work_card_facts_of(&scope, &every, Snapshot::new(1))
            .await
            .expect("trait facts");
        assert_eq!(forwarded.len(), 1);
        assert_eq!(forwarded[0].id, node.core.id);
        assert_eq!(forwarded[0].column.as_deref(), Some("to\u{0}do"));
        assert_eq!(forwarded[0].key, node.core.name.as_str());
        assert_eq!(forwarded[0].first_start, Snapshot::new(1));
        assert_eq!(forwarded[0].current_start, Snapshot::new(1));
        assert_eq!(forwarded[0].step_column, None);
        assert!(!forwarded[0].archived);
        assert!(forwarded[0].pinned);
        let orders = port
            .work_card_orders_in(&scope, &["to\u{0}do".to_owned()], Snapshot::new(1))
            .await
            .expect("trait orders");
        assert_eq!(orders, [hylla_storage::WorkCardOrder::from(&forwarded[0])]);
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].column.as_deref(), Some("to\u{0}do"));
        assert!(facts[0].pinned);
        assert_eq!(facts[0].thread_latest, Snapshot::new(1));
        assert!(
            port.work_card_facts_of(&Scope::Corpus, &every, Snapshot::new(1))
                .await
                .expect("wrong facts scope")
                .is_empty()
        );
        for (pin, latest) in [(2, 2), (3, 3), (4, 2)] {
            let pinned = port
                .work_card_facts_of(&scope, &every, Snapshot::new(pin))
                .await
                .expect("activity pin");
            let held = pinned
                .iter()
                .find(|fact| fact.id == node.core.id)
                .expect("target fact");
            assert_eq!(held.thread_latest, Snapshot::new(latest), "pin {pin}");
            assert_eq!(held.column.as_deref(), Some("doing"));
            assert!(held.archived);
            assert!(!held.pinned);
            assert_eq!(held.first_start, Snapshot::new(1));
            assert_eq!(held.current_start, Snapshot::new(2));
        }
        for payload in [
            serde_json::json!({"column": 3}),
            serde_json::json!({"archived": "false"}),
            serde_json::json!({"pinned": 1}),
        ] {
            let id = node.core.id.to_string();
            storage
                .conn
                .with_conn(move |conn| {
                    conn.execute(
                        "UPDATE nodes SET content = ?1 WHERE node_id = ?2",
                        (payload.to_string(), &id),
                    )?;
                    Ok(())
                })
                .await
                .expect("owned malformed fixture");
            let refused = every_card(&storage, &scope, Snapshot::new(1)).await;
            assert!(
                matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == node.core.id),
                "{refused:?}"
            );
        }
        // A name of bad bytes, in a row whose content is fine.
        let id = node.core.id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET content = '{}', name = X'FF' WHERE node_id = ?1",
                    [&id],
                )?;
                Ok(())
            })
            .await
            .expect("owned malformed fixture");
        let refused = every_card(&storage, &scope, Snapshot::new(1)).await;
        assert!(
            matches!(&refused, Err(SqliteError::WorkNodeCorrupt { id, .. }) if *id == node.core.id),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn compact_run_card_facts_keep_step_column_and_archive_flags() {
        let storage = work_store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut card = make_node(&artifact, "run-card", 1);
        card.core.kind = "work.card".into();
        card.core.content = Some(
            serde_json::json!({
                "body": "running", "archived": true, "pinned": true
            })
            .to_string(),
        );
        let mut run = make_node(&artifact, "run", 1);
        run.core.kind = "work.run".into();
        let mut step = edge_between(&artifact, "run-card", "run", 1);
        step.relation_kind = Some("step_of".into());
        let mut changes = make_changeset(scope.clone(), vec![card.clone(), run]);
        changes.edges.push(step);
        apply(&storage, changes).await;
        let port: &dyn hylla_storage::Storage = &storage;
        let facts = port
            .work_card_facts_of(
                &scope,
                &hylla_storage::WorkCardSelection::IdsStarting(String::new()),
                Snapshot::new(1),
            )
            .await
            .expect("run facts");
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].id, card.core.id);
        assert_eq!(facts[0].column, None);
        assert_eq!(facts[0].step_column.as_deref(), Some("running"));
        assert!(facts[0].archived);
        assert!(facts[0].pinned);
    }

    #[tokio::test]
    async fn pinned_pair_read_preserves_every_requested_result() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut first = make_node(&artifact, "pair-target", 1);
        first.core.name = "first".into();
        let mut unrelated = make_many_nodes(&artifact, 24, 1);
        unrelated.push(first.clone());
        apply(&storage, make_changeset(scope.clone(), unrelated)).await;
        let mut second = make_node(&artifact, "pair-target", 2);
        second.core.name = "second".into();
        apply(&storage, make_changeset(scope.clone(), vec![second])).await;
        let port: &dyn hylla_storage::Storage = &storage;
        let pairs = vec![
            (first.core.id.clone(), Snapshot::new(2)),
            (first.core.id.clone(), Snapshot::new(0)),
            (first.core.id.clone(), Snapshot::new(1)),
            (first.core.id.clone(), Snapshot::new(1)),
        ];
        let before = storage.reader_payload_row_count();
        let rows = port.get_node_pairs(&scope, &pairs).await.expect("batch");
        assert_eq!(rows.len(), pairs.len());
        assert_eq!(rows[0].as_ref().unwrap().core.name.as_str(), "second");
        assert!(
            matches!(&rows[1], Err(hylla_storage::StorageError::NodeNotFound { id, .. }) if *id == first.core.id)
        );
        assert_eq!(rows[2].as_ref().unwrap().core.name.as_str(), "first");
        assert_eq!(rows[3].as_ref().unwrap().core.name.as_str(), "first");
        assert_eq!(storage.reader_payload_row_count(), before + 3);
        assert!(port.get_node_pairs(&scope, &[]).await.unwrap().is_empty());
        assert_eq!(storage.reader_payload_row_count(), before + 3);
        let foreign = port.get_node_pairs(&Scope::Corpus, &pairs).await.unwrap();
        assert_eq!(foreign.len(), pairs.len());
        assert!(
            foreign
                .iter()
                .all(|row| matches!(row, Err(hylla_storage::StorageError::NodeNotFound { .. })))
        );
    }

    #[tokio::test]
    async fn pinned_pair_query_uses_identity_indexes() {
        let storage = store().await;
        storage.conn.with_read(|conn| {
            let sql = format!("EXPLAIN QUERY PLAN {}", node_pairs_sql(Layout::NullOpen));
            let mut statement = conn.prepare(&sql)?;
            let plan = statement.query_map(rusqlite::params!["[]", "artifact", "test", "main", Snapshot::SCALE], |row| row.get::<_, String>(3))?.collect::<Result<Vec<_>, _>>()?;
            assert!(plan.iter().any(|line| line.starts_with("SEARCH nodes USING INDEX sqlite_autoindex_nodes_") && line.contains("scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND snapshot_start<?")), "{plan:?}");
            assert!(plan.iter().any(|line| line.starts_with("SEARCH succ USING COVERING INDEX sqlite_autoindex_nodes_") && line.contains("scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND snapshot_start>? AND snapshot_start<?")), "{plan:?}");
            assert!(!plan.iter().any(|line| line.starts_with("SCAN nodes") || line.starts_with("SCAN succ")), "{plan:?}");
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn pinned_pair_read_matches_single_reads_across_temporal_shapes() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let w1 = Snapshot::working(1, 1).unwrap();
        let mut rows = Vec::new();
        for key in ["overlay", "superseded"] {
            let mut first = make_node(&artifact, key, c1.value());
            first.version.snapshot_end = Some(w1);
            rows.push(first);
        }
        rows.push(make_node(&artifact, "overlay", w1.value()));
        rows.push(make_node(&artifact, "superseded", c3.value()));
        let mut deleted = make_node(&artifact, "deleted", c1.value());
        deleted.version.snapshot_end = Some(c3);
        rows.push(deleted);
        storage
            .seed_raw(make_changeset(scope.clone(), rows))
            .await
            .unwrap();
        let mut pairs = Vec::new();
        for key in ["overlay", "superseded", "deleted"] {
            let id = make_node(&artifact, key, c1.value()).core.id;
            for at in [
                Snapshot::new(0),
                c1,
                w1,
                Snapshot::committed(2).unwrap(),
                c3,
                Snapshot::working(3, 1).unwrap(),
            ] {
                pairs.push((id.clone(), at));
            }
        }
        let port: &dyn hylla_storage::Storage = &storage;
        let batch = port.get_node_pairs(&scope, &pairs).await.unwrap();
        assert_eq!(batch.len(), pairs.len());
        for ((id, at), result) in pairs.iter().zip(batch) {
            let single = port.get_node_at(&scope, id, *at).await;
            match (result, single) {
                (Ok(batch), Ok(single)) => assert_eq!(batch, single),
                (
                    Err(hylla_storage::StorageError::NodeNotFound { scope: a, id: x }),
                    Err(hylla_storage::StorageError::NodeNotFound { scope: b, id: y }),
                ) => assert_eq!((a, x), (b, y)),
                (batch, single) => {
                    panic!("pair {id} at {at:?}: batch {batch:?}, single {single:?}")
                }
            }
        }
    }

    #[tokio::test]
    async fn pinned_identity_read_returns_only_its_historical_payload() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut first = make_node(&artifact, "target", 1);
        first.core.name = "first".into();
        let mut nodes = make_many_nodes(&artifact, 24, 1);
        nodes.push(first.clone());
        apply(&storage, make_changeset(scope.clone(), nodes)).await;
        let mut second = make_node(&artifact, "target", 2);
        second.core.name = "second".into();
        apply(&storage, make_changeset(scope.clone(), vec![second])).await;
        let before = storage.reader_payload_row_count();
        let port: &dyn hylla_storage::Storage = &storage;
        let old = port
            .get_node_at(&scope, &first.core.id, Snapshot::new(1))
            .await
            .expect("historical identity");
        assert_eq!(old.core.name.as_str(), "first");
        assert_eq!(old.version.snapshot_start, Snapshot::new(1));
        assert_eq!(old.version.snapshot_end, Some(Snapshot::new(2)));
        assert!(matches!(
            port.get_node_at(&Scope::Corpus, &first.core.id, Snapshot::new(1))
                .await,
            Err(hylla_storage::StorageError::NodeNotFound { .. })
        ));
        assert_eq!(storage.reader_payload_row_count(), before + 1);
        assert!(matches!(
            port.get_node_at(&scope, &first.core.id, Snapshot::new(0))
                .await,
            Err(hylla_storage::StorageError::NodeNotFound { .. })
        ));
        assert_eq!(
            storage.reader_payload_row_count(),
            before + 1,
            "missing identity maps nothing"
        );
    }

    #[tokio::test]
    async fn as_of_read_sees_a_closed_historical_window() {
        let storage = store().await;
        let artifact = artifact();
        let mut v1 = make_node(&artifact, "thing", 1);
        v1.core.name = "v1-name".into();
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), vec![v1.clone()]),
        )
        .await;

        let mut v2 = make_node(&artifact, "thing", 2);
        v2.core.name = "v2-name".into();
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), vec![v2.clone()]),
        )
        .await;

        // HEAD (snapshot = None) sees the v2 row.
        let head = storage
            .get_node(&v2.core.scope, &v2.core.id)
            .await
            .expect("head read");
        assert_eq!(head.core.name.as_str(), "v2-name");

        // at(1) (the as_of sugar) must resolve to the CLOSED v1 row, not HEAD.
        let mut historical: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        assert_eq!(historical.len(), 1);
        let row = historical.remove(0);
        assert_eq!(row.core.name.as_str(), "v1-name");
        assert_eq!(row.version.snapshot_start, Snapshot::new(1));
        assert_eq!(row.version.snapshot_end, Some(Snapshot::new(2)));
    }

    /// Each of the five typed comparators returns the correct node set across a
    /// three-snapshot lineage (rows `[1,2)`, `[2,3)`, `[3,∞)`): `At` =
    /// point-in-time containment, the four inequalities select history by
    /// `snapshot_start`. Out-of-range predicates return the empty set, never
    /// panic (fail-quiet-empty is correct here — an empty result is a valid
    /// answer, distinct from the typed errors the MCP resolver raises).
    #[tokio::test]
    async fn typed_comparators_select_the_right_history_sets() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // COMMITTED bands 1/2/3 (snapshot_start = N*SCALE) — the range/history
        // comparators are committed-only (F2), so the lineage MUST be built on
        // band boundaries, not raw unscaled snapshots.
        for band in 1..=3 {
            let vs = Snapshot::committed(band).unwrap().value();
            let mut n = make_node(&artifact, "thing", vs);
            n.core.name = format!("v{band}-name").into();
            apply(&storage, make_changeset(scope.clone(), vec![n])).await;
        }

        // snapshot_start values present: 1·SCALE, 2·SCALE, 3·SCALE.
        let names = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let mut got: Vec<String> = storage
                    .nodes(NodeQuery {
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    })
                    .map(|r| r.expect("item").core.name.to_string())
                    .collect()
                    .await;
                got.sort();
                got
            }
        };

        let s = Snapshot::committed(2).unwrap();
        // At(2·SCALE): the row whose window contains it = [2·SCALE,3·SCALE) → v2.
        assert_eq!(names(Some(SnapshotPredicate::At(s))).await, vec!["v2-name"]);
        // Before(2·SCALE): snapshot_start < 2·SCALE → v1.
        assert_eq!(
            names(Some(SnapshotPredicate::Before(s))).await,
            vec!["v1-name"]
        );
        // AtOrBefore(2·SCALE): snapshot_start <= 2·SCALE → v1, v2.
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrBefore(s))).await,
            vec!["v1-name", "v2-name"]
        );
        // After(2·SCALE): snapshot_start > 2·SCALE → v3.
        assert_eq!(
            names(Some(SnapshotPredicate::After(s))).await,
            vec!["v3-name"]
        );
        // AtOrAfter(2·SCALE): snapshot_start >= 2·SCALE → v2, v3.
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrAfter(s))).await,
            vec!["v2-name", "v3-name"]
        );
        // None = HEAD (open window) → v3.
        assert_eq!(names(None).await, vec!["v3-name"]);
        // Out-of-range: Before(band 1) and After(band 99) are empty, not panics.
        assert!(
            names(Some(SnapshotPredicate::Before(
                Snapshot::committed(1).unwrap()
            )))
            .await
            .is_empty()
        );
        assert!(
            names(Some(SnapshotPredicate::After(
                Snapshot::committed(99).unwrap()
            )))
            .await
            .is_empty()
        );
    }

    /// F2 falsification lock: a WORKING-band row (`snapshot_start % SCALE != 0`,
    /// an in-flight GDD edit) is INVISIBLE to every committed-range/history
    /// comparator (`Before`/`AtOrBefore`/`After`/`AtOrAfter`) yet still VISIBLE
    /// to the EXACT `At(working)` read — a GDD session reads its own state, but
    /// its uncommitted keystrokes never leak into a release range or a
    /// lagom-pinned snapshot-bound read. One identity, two windows: committed
    /// band 1 `[1·SCALE, working)` then working `(1,5)` `[1·SCALE+5, ∞)`.
    #[tokio::test]
    async fn working_band_row_hidden_from_ranges_but_visible_to_exact_at() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Committed band-1 row, then a working-band edit on the SAME identity —
        // apply closes the committed window at the working snapshot.
        let committed_snap = Snapshot::committed(1).unwrap();
        let working_snap = Snapshot::working(1, 5).unwrap();
        let mut c = make_node(&artifact, "thing", committed_snap.value());
        c.core.name = "committed-v1".into();
        apply(&storage, make_changeset(scope.clone(), vec![c])).await;
        let mut w = make_node(&artifact, "thing", working_snap.value());
        w.core.name = "wip".into();
        // `seed_raw` (apply minus the working-band guard): a working row is a GDD
        // artifact the public `apply` now rejects, but this read-hiding test must
        // place one directly to prove ranges exclude it.
        storage
            .seed_raw(make_changeset(scope.clone(), vec![w]))
            .await
            .expect("seed working row");

        let names = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let mut got: Vec<String> = storage
                    .nodes(NodeQuery {
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    })
                    .map(|r| r.expect("item").core.name.to_string())
                    .collect()
                    .await;
                got.sort();
                got
            }
        };

        // The working row's snapshot_start (1·SCALE+5) falls inside every one of
        // these committed windows, yet it is excluded as working-band — only the
        // committed row is ever returned.
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrAfter(committed_snap))).await,
            vec!["committed-v1"],
            "working row excluded from >= committed read"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::After(
                Snapshot::committed(0).unwrap()
            )))
            .await,
            vec!["committed-v1"],
            "working row excluded from > committed read"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::Before(
                Snapshot::committed(2).unwrap()
            )))
            .await,
            vec!["committed-v1"],
            "working row excluded from < committed read"
        );
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrBefore(
                Snapshot::committed(2).unwrap()
            )))
            .await,
            vec!["committed-v1"],
            "working row excluded from <= committed read"
        );

        // But the EXACT working snapshot resolves the working row itself — GDD
        // reads its own in-flight state.
        assert_eq!(
            names(Some(SnapshotPredicate::At(working_snap))).await,
            vec!["wip"],
            "At(working) sees the working row"
        );
        // And At(committed) still sees the now-closed committed row.
        assert_eq!(
            names(Some(SnapshotPredicate::At(committed_snap))).await,
            vec!["committed-v1"],
            "At(committed) sees the closed committed row"
        );
    }

    /// RETRO discriminator (nodes AND edges): a FRESH identity
    /// that only ever opened a working-band row (`working(1,1)`, no committed
    /// history) is a GHOST at a later COMMITTED `as_of` — a committed
    /// point-in-time read must NOT surface the in-flight overlay, yet HEAD and
    /// the working-pinned `At(working(1,1))` read still resolve it. Pre-fix,
    /// `At(committed(2))`'s window `[.. , 2·SCALE]` wrongly contained the
    /// working row's `[SCALE+1, ∞)` open window and leaked the ghost.
    #[tokio::test]
    async fn bulk_identity_reads_respect_working_and_committed_pins() {
        use futures::TryStreamExt;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let working = Snapshot::working(1, 1).expect("working pin");
        let committed = Snapshot::committed(2).expect("committed pin");
        let ghost = make_node(&artifact, "ghost", working.value());
        let id = ghost.core.id.clone();
        let edge = edge_between(&artifact, "ghost", "other", working.value());
        let target = edge.to.clone();
        let other = make_node(&artifact, "other", working.value());
        let mut changes = make_changeset(scope.clone(), vec![ghost, other]);
        changes.edges.push(edge);
        storage.seed_raw(changes).await.expect("working fixture");

        for (pin, expected) in [(working, 1), (committed, 0)] {
            let nodes: Vec<Node> = storage
                .nodes_by_ids_at(&scope, std::slice::from_ref(&id), pin)
                .try_collect()
                .await
                .expect("bulk nodes");
            assert_eq!(nodes.len(), expected, "node pin {pin:?}");
            if let Some(node) = nodes.first() {
                assert_eq!(node.core.id, id);
                assert_eq!(node.version.snapshot_start, working);
            }
            for (incoming, endpoint) in [(false, &id), (true, &target)] {
                let edges: Vec<Edge> = storage
                    .edges_by_ids_at(&scope, std::slice::from_ref(endpoint), incoming, &[], pin)
                    .try_collect()
                    .await
                    .expect("bulk edges");
                assert_eq!(
                    edges.len(),
                    expected,
                    "edge pin {pin:?}, incoming {incoming}"
                );
                if let Some(edge) = edges.first() {
                    assert_eq!(edge.from, id);
                    assert_eq!(edge.to, target);
                    assert_eq!(edge.version.snapshot_start, working);
                }
            }
        }
    }

    /// The label read of named ids answers what the scope read at the same
    /// snapshot answers for those ids, label for label: at HEAD, at a committed
    /// pin, at a pin after a row closed, and at a working pin. An id with no row
    /// is omitted. The working band is the store's own rule, so both reads must
    /// agree on a row a session has open, on one it closed and on a ghost it made.
    #[tokio::test]
    async fn node_labels_by_ids_answer_as_the_scope_read_does() {
        use std::collections::{HashMap, HashSet};

        use futures::TryStreamExt;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("pin");
        let c2 = Snapshot::committed(2).expect("pin");
        let session = Snapshot::working(1, 5).expect("working pin");
        let mut kept = make_node(&artifact, "kept", c1.value());
        kept.core.name = "committed-v1".into();
        kept.core.veracity = Some(0.25);
        let retired = make_node(&artifact, "retired", c1.value());
        let other = make_node(&artifact, "other", c1.value());
        apply(
            &storage,
            make_changeset(scope.clone(), vec![kept.clone(), retired.clone(), other]),
        )
        .await;
        // Closed with no successor: present at the first pin, gone at the second.
        storage
            .conn
            .execute(
                "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2",
                (c2.value(), retired.core.id.as_str().to_owned()),
            )
            .await
            .expect("retire");
        let mut wip = make_node(&artifact, "kept", session.value());
        wip.core.name = "wip".into();
        let ghost = make_node(
            &artifact,
            "ghost",
            Snapshot::working(1, 1).expect("working").value(),
        );
        storage
            .seed_raw(make_changeset(scope.clone(), vec![wip, ghost.clone()]))
            .await
            .expect("working rows");
        let missing = NodeIdBuilder::new(&artifact).segment("missing").build();
        let named = vec![
            kept.core.id.clone(),
            retired.core.id.clone(),
            ghost.core.id.clone(),
            missing.clone(),
        ];

        let at = |pin| Some(SnapshotPredicate::At(pin));
        for (case, snapshot, ids, expected) in [
            ("HEAD", None, named.clone(), vec![&kept, &ghost]),
            (
                "a committed pin",
                at(c1),
                named.clone(),
                vec![&kept, &retired],
            ),
            (
                "a pin after a row closed",
                at(c2),
                named.clone(),
                vec![&kept],
            ),
            (
                "a working pin",
                at(session),
                named.clone(),
                vec![&kept, &retired, &ghost],
            ),
            ("only an absent id", None, vec![missing.clone()], vec![]),
        ] {
            let wanted: HashSet<NodeId> = ids.iter().cloned().collect();
            let oracle: HashMap<NodeId, (String, String, Option<f32>)> = storage
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot,
                    ..Default::default()
                })
                .try_filter(|node| std::future::ready(wanted.contains(&node.core.id)))
                .map_ok(|node| {
                    (
                        node.core.id,
                        (
                            node.core.kind.to_string(),
                            node.core.name.to_string(),
                            node.core.veracity,
                        ),
                    )
                })
                .try_collect()
                .await
                .expect("scope read");
            let rows: Vec<NodeLabelRow> =
                hylla_storage::Storage::node_labels_by_ids(&storage, &scope, &ids, snapshot)
                    .try_collect()
                    .await
                    .unwrap_or_else(|err| panic!("{case}: label read: {err:?}"));
            let labels: HashMap<NodeId, (String, String, Option<f32>)> = rows
                .iter()
                .map(|row| {
                    (
                        row.id.clone(),
                        (row.kind.clone(), row.name.clone(), row.veracity),
                    )
                })
                .collect();
            assert_eq!(labels.len(), rows.len(), "{case}: one row per id");
            assert_eq!(labels, oracle, "{case}: the scope read's answer");
            let present: HashSet<NodeId> = expected.iter().map(|n| n.core.id.clone()).collect();
            assert_eq!(
                labels.keys().cloned().collect::<HashSet<_>>(),
                present,
                "{case}: the ids present"
            );
        }
    }

    /// The label read of a few named ids in a scope of 50,000 nodes reads those
    /// rows alone and no payload column. Every row's locator is broken, which
    /// the full read refuses, so a label read that took a payload column would
    /// fail here, and it counts no payload row. Each statement it issues seeks
    /// the primary key on the id and scans no table, and a read costs a small
    /// share of the VM steps of a read that visits every row of the scope.
    #[tokio::test]
    async fn node_labels_by_ids_read_only_the_named_rows_and_no_payload() {
        use futures::TryStreamExt;

        const NODES: i64 = 50_000;
        const PROBES: i64 = 50;
        const CONTROL_RATIO: u64 = 100;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = |n: i64| {
            NodeIdBuilder::new(&artifact)
                .segment(format!("fn_{n:05}"))
                .build()
        };
        let prefix = id(0)
            .as_str()
            .strip_suffix("fn_00000")
            .expect("the segment ends the id")
            .to_owned();
        let (kind, artifact_id, branch) = scope_columns(&scope);
        let columns = (
            kind.to_owned(),
            artifact_id.to_owned(),
            branch.to_owned(),
            prefix,
        );
        let start = Snapshot::committed(1).expect("pin").value();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    &format!(
                        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i + 1 FROM n WHERE i + 1 < {NODES})
                         INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                             locator_json, snapshot_start, content, veracity)
                         SELECT ?1, ?2, ?3, ?4 || printf('fn_%05d', i), 'code.Function',
                                printf('fn_%05d', i), '{{', {start}, 'a body', 0.5
                         FROM n"
                    ),
                    (&columns.0, &columns.1, &columns.2, &columns.3),
                )?;
                Ok(())
            })
            .await
            .expect("seed the nodes");
        let mut ids: Vec<NodeId> = (0..PROBES).map(|p| id(p * (NODES / PROBES))).collect();
        ids.push(id(NODES + 1));
        let committed = Snapshot::committed(1).expect("pin");
        let full: Result<Vec<Node>, _> = storage
            .nodes_by_ids_at(&scope, &ids, committed)
            .try_collect()
            .await;
        assert!(full.is_err(), "the full read must refuse: {full:?}");

        let mut faults = Vec::new();
        for (shape, snapshot) in [
            ("HEAD", None),
            ("a committed pin", Some(SnapshotPredicate::At(committed))),
            (
                "a working pin",
                Some(SnapshotPredicate::At(
                    Snapshot::working(1, 1).expect("working pin"),
                )),
            ),
        ] {
            let control = {
                let before = storage.reader_vm_step_count();
                let rows = storage
                    .node_ids(NodeQuery {
                        scope: Some(scope.clone()),
                        kinds: vec!["no_such_kind".into()],
                        snapshot,
                        ..Default::default()
                    })
                    .count()
                    .await;
                assert_eq!(rows, 0);
                storage.reader_vm_step_count() - before
            };
            let _ = take_issued_statements();
            let _ = take_issued_params();
            let payload = storage.reader_payload_row_count();
            let before = storage.reader_vm_step_count();
            let rows: Vec<NodeLabelRow> =
                hylla_storage::Storage::node_labels_by_ids(&storage, &scope, &ids, snapshot)
                    .try_collect()
                    .await
                    .unwrap_or_else(|err| panic!("{shape}: label read: {err:?}"));
            let steps = storage.reader_vm_step_count() - before;
            let statements = take_issued_statements();
            let params = take_issued_params();
            assert_eq!(rows.len() as i64, PROBES, "{shape}: the named rows");
            assert!(
                rows.iter().all(|row| row.kind == "code.Function"
                    && row.id.as_str().ends_with(row.name.as_str())
                    && row.veracity == Some(0.5)),
                "{shape}: {rows:?}"
            );
            assert_eq!(
                storage.reader_payload_row_count(),
                payload,
                "{shape}: the label read counted payload rows"
            );
            assert!(!statements.is_empty(), "{shape}: no statement issued");
            for (sql, params) in statements.into_iter().zip(params) {
                let select = sql.split(" FROM nodes").next().unwrap_or_default();
                for payload in [
                    "content",
                    "locator_json",
                    "enrichment_json",
                    "external_calls_json",
                    "split_label_json",
                ] {
                    if select.contains(payload) {
                        faults.push(format!("{shape}: selects {payload}: {sql}"));
                    }
                }
                let plan = plan_of(&storage, sql, params).await;
                let seeks = plan.iter().any(|step| {
                    step.starts_with("SEARCH nodes USING") && step.contains("node_id=?")
                });
                let scans = plan
                    .iter()
                    .any(|step| step.starts_with("SCAN nodes") || step.contains("TEMP B-TREE"));
                if !seeks || scans {
                    faults.push(format!("{shape}: plan {plan:?}"));
                }
            }
            eprintln!("NODE_LABELS {shape}: {steps} steps; the unindexed control {control}");
            if steps * CONTROL_RATIO >= control {
                faults.push(format!(
                    "{shape}: {steps} steps, the unindexed control {control}"
                ));
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }

    // A recursive call has two real endpoints without adding a second node identity.
    fn recursive_call(artifact: &ArtifactRef, name: &str, version: i64) -> Edge {
        Edge {
            relation_kind: Some("calls".into()),
            ..edge_between(artifact, name, name, version)
        }
    }

    #[tokio::test]
    async fn committed_as_of_excludes_fresh_working_band_ghost_nodes_and_edges() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let w = Snapshot::working(1, 1).unwrap();

        // Fresh working-band node + edge (no committed predecessor). `seed_raw`
        // (apply minus the working-band guard) places the overlay rows the
        // public `apply` now rejects, exactly as a live GDD `EdgeOpen`/`Open`
        // fold would leave them mid-session.
        let ghost = make_node(&artifact, "ghost", w.value());
        let mut cs = make_changeset(scope.clone(), vec![ghost]);
        cs.edges = vec![recursive_call(&artifact, "ghost", w.value())];
        storage.seed_raw(cs).await.expect("seed working overlay");

        // HEAD keeps the overlay (the live GDD Phase-A read).
        let head_nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        assert_eq!(head_nodes.len(), 1, "HEAD keeps the working node");
        let head_edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(|r| r.expect("edge"))
            .collect()
            .await;
        assert_eq!(head_edges.len(), 1, "HEAD keeps the working edge");

        // Working-pinned `At(working(1,1))` resolves its own overlay.
        let pinned_nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(w)),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        assert_eq!(pinned_nodes.len(), 1, "At(working) sees the working node");
        let pinned_edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(w)),
                ..Default::default()
            })
            .map(|r| r.expect("edge"))
            .collect()
            .await;
        assert_eq!(pinned_edges.len(), 1, "At(working) sees the working edge");

        // The discriminator: a COMMITTED `as_of` excludes both — the ghost is
        // gone (nodes AND edges).
        let committed_nodes: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(Snapshot::committed(2).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("node"))
            .collect()
            .await;
        assert!(
            committed_nodes.is_empty(),
            "committed as_of excludes the working node ghost"
        );
        let committed_edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(Snapshot::committed(2).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("edge"))
            .collect()
            .await;
        assert!(
            committed_edges.is_empty(),
            "committed as_of excludes the working edge ghost"
        );
    }

    /// P1-vanish discriminator: a committed original FIRST-EDITED
    /// this session (its committed row closed at a WORKING end-stamp
    /// `working(1,1)`, an open working successor above it) must STILL resolve its
    /// committed truth at `At(committed(*))` mid-session — a working end-stamp is
    /// a not-yet-promoted close and does NOT hide the row from committed
    /// time-travel. Pre-fix the `snapshot_end > v` guard hid the original at
    /// `At(committed(2))` (`working(1,1) < 2·SCALE`), so the identity vanished
    /// from committed truth. HEAD sees the working successor; a working-pinned
    /// read sees it too; committed points see the committed original.
    #[tokio::test]
    async fn committed_at_honors_committed_end_stamps_only_p1_no_vanish() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let w1 = Snapshot::working(1, 1).unwrap();

        // The committed original, CLOSED at the working first-edit stamp (the
        // exact shape `advance_working`'s first edit leaves): [committed(1),
        // working(1,1)).
        let mut committed = make_node(&artifact, "orig", c1.value());
        committed.core.name = "committed-truth".into();
        committed.version.snapshot_end = Some(w1);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![committed]))
            .await
            .expect("seed closed committed original");
        // The open working successor at working(1,1).
        let mut working = make_node(&artifact, "orig", w1.value());
        working.core.name = "working-edit".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![working]))
            .await
            .expect("seed open working successor");

        let names_at = |pred: Option<SnapshotPredicate>| {
            let storage = &storage;
            let scope = scope.clone();
            async move {
                let mut got: Vec<String> = storage
                    .nodes(NodeQuery {
                        scope: Some(scope),
                        snapshot: pred,
                        ..Default::default()
                    })
                    .map(|r| r.expect("node").core.name.to_string())
                    .collect::<Vec<_>>()
                    .await;
                got.sort();
                got
            }
        };

        // THE discriminator: committed truth resolves at BOTH committed points,
        // even At(committed(2)) whose value exceeds the working end-stamp.
        assert_eq!(
            names_at(Some(SnapshotPredicate::At(c1))).await,
            vec!["committed-truth"],
            "committed original resolves at At(committed(1))"
        );
        assert_eq!(
            names_at(Some(SnapshotPredicate::At(Snapshot::committed(2).unwrap()))).await,
            vec!["committed-truth"],
            "committed original still resolves at At(committed(2)) — no P1 vanish"
        );
        // HEAD + working-pinned reads see the live working successor.
        assert_eq!(
            names_at(None).await,
            vec!["working-edit"],
            "HEAD sees the open working successor"
        );
        assert_eq!(
            names_at(Some(SnapshotPredicate::At(w1))).await,
            vec!["working-edit"],
            "working-pinned At(working(1,1)) resolves the in-flight successor"
        );
    }

    /// D6 P8 discriminator: a STRANDED band-1 first-edit-close residue (a
    /// committed original closed at a WORKING end-stamp that was never promoted)
    /// must STOP resolving once a LATER committed truth supersedes the identity —
    /// otherwise `At(committed(3))` double-resolves BOTH the stale residue and the
    /// later truth. Shape: `orig` = `[committed(1), working(1,1))` stranded residue
    /// + `[committed(3), None)` later committed truth. Pre-fix the working-end-stamp
    /// honor disjunct (`snapshot_end % SCALE <> 0`) resurfaced the residue at
    /// `At(committed(3))`; D6's correlated committed-successor `NOT EXISTS` withdraws
    /// the honor because `committed(3)` (`% SCALE = 0`, `> working(1,1)`, `<= 3·SCALE`)
    /// supersedes it → EXACTLY the later truth resolves. Edges carve out identically.
    #[tokio::test]
    async fn committed_at_drops_stranded_residue_below_later_committed_truth_p8() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let w1 = Snapshot::working(1, 1).unwrap();

        // NODE: stranded band-1 residue [committed(1), working(1,1)) — a first-edit
        // close that was never promoted (working end-stamp still on the row).
        let mut stale = make_node(&artifact, "orig", c1.value());
        stale.core.name = "stale-residue".into();
        stale.version.snapshot_end = Some(w1);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![stale]))
            .await
            .expect("seed stranded residue");
        // The LATER committed truth [committed(3), None).
        let mut truth = make_node(&artifact, "orig", c3.value());
        truth.core.name = "later-truth".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![truth]))
            .await
            .expect("seed later committed truth");

        // EDGE: same shape on the edge stream (both streams carve out).
        let mut stale_e = recursive_call(&artifact, "orig", c1.value());
        stale_e.version.snapshot_end = Some(w1);
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![stale_e];
                cs
            })
            .await
            .expect("seed stranded edge residue");
        let truth_e = recursive_call(&artifact, "orig", c3.value());
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![truth_e];
                cs
            })
            .await
            .expect("seed later committed edge truth");

        // THE discriminator: At(committed(3)) returns EXACTLY the later truth —
        // the stranded residue no longer double-resolves.
        let node_names: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(c3)),
                ..Default::default()
            })
            .map(|r| r.expect("node").core.name.to_string())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(
            node_names,
            vec!["later-truth"],
            "At(committed(3)) resolves ONLY the later committed node truth"
        );
        let edge_starts: Vec<i64> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(c3)),
                ..Default::default()
            })
            .map(|r| r.expect("edge").version.snapshot_start.value())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(
            edge_starts,
            vec![c3.value()],
            "At(committed(3)) resolves ONLY the later committed edge truth"
        );

        // Sanity: At(committed(1)) still sees the original at its own point (no
        // committed successor supersedes it at-or-before committed(1)).
        let at_c1: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(c1)),
                ..Default::default()
            })
            .map(|r| r.expect("node").core.name.to_string())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(
            at_c1,
            vec!["stale-residue"],
            "At(committed(1)) still resolves the original at its own point"
        );
    }

    /// `ClosedAfter` counts only a COMMITTED close: a working end-stamp is an
    /// in-flight GDD edit that may yet be abandoned, so a reader asking what
    /// went away since a write is never told of it. The committed close beside
    /// it is the positive control.
    #[tokio::test]
    async fn closed_after_counts_a_committed_close_and_never_a_working_end_stamp() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let w1 = Snapshot::working(1, 1).unwrap();
        let mut in_flight = make_node(&artifact, "in-flight", c1.value());
        in_flight.version.snapshot_end = Some(w1);
        let mut committed = make_node(&artifact, "closed", c1.value());
        committed.version.snapshot_end = Some(c2);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![in_flight, committed]))
            .await
            .expect("seed both closes");
        let names: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::ClosedAfter(Snapshot::new(0))),
                ..Default::default()
            })
            .map(|r| r.expect("node").core.id.to_string())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(names[0].ends_with("closed"), "{names:?}");
    }

    /// D6 SAME-BAND BOUNDARY (the finding-6 double-resolve): a stranded residue
    /// `[committed(1), working(3,1))` whose WORKING close stamp
    /// (`working(3,1) = 3*SCALE+1`) sits ABOVE the later committed truth's
    /// `snapshot_start` (`committed(3) = 3*SCALE`). The ordinary `snapshot_end > v`
    /// arm (now committed-end-only) must NOT resolve the working stamp, and the
    /// successor probe (now anchored on `snapshot_start`, not `snapshot_end`) must
    /// still detect the band-3 truth as the successor. `At(committed(3))` resolves
    /// EXACTLY the truth — never both.
    #[tokio::test]
    async fn committed_at_drops_stranded_residue_at_same_band_boundary_d6() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let w31 = Snapshot::working(3, 1).unwrap(); // 3*SCALE+1 > committed(3)

        let mut stale = make_node(&artifact, "orig", c1.value());
        stale.core.name = "stale-residue".into();
        stale.version.snapshot_end = Some(w31);
        storage
            .seed_raw(make_changeset(scope.clone(), vec![stale]))
            .await
            .expect("seed boundary residue");
        let mut truth = make_node(&artifact, "orig", c3.value());
        truth.core.name = "later-truth".into();
        storage
            .seed_raw(make_changeset(scope.clone(), vec![truth]))
            .await
            .expect("seed later truth");

        let mut stale_e = recursive_call(&artifact, "orig", c1.value());
        stale_e.version.snapshot_end = Some(w31);
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![stale_e];
                cs
            })
            .await
            .expect("seed boundary edge residue");
        let truth_e = recursive_call(&artifact, "orig", c3.value());
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![truth_e];
                cs
            })
            .await
            .expect("seed later edge truth");

        let node_names: Vec<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(c3)),
                ..Default::default()
            })
            .map(|r| r.expect("node").core.name.to_string())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(
            node_names,
            vec!["later-truth"],
            "At(committed(3)) resolves ONLY the truth at the same-band boundary"
        );
        let edge_starts: Vec<i64> = storage
            .edges(EdgeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::At(c3)),
                ..Default::default()
            })
            .map(|r| r.expect("edge").version.snapshot_start.value())
            .collect::<Vec<_>>()
            .await;
        assert_eq!(
            edge_starts,
            vec![c3.value()],
            "At(committed(3)) resolves ONLY the edge truth at the same-band boundary"
        );
    }

    #[tokio::test]
    async fn edges_stream_and_page_round_trip() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let c = make_node(&artifact, "c", 1);
        let e1 = edge_between(&artifact, "a", "b", 1);
        let e2 = edge_between(&artifact, "a", "c", 1);

        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b, c]);
        cs.edges = vec![e1.clone(), e2.clone()];
        apply(&storage, cs).await;

        let mut streamed: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        streamed.sort_by(|x, y| x.to.as_str().cmp(y.to.as_str()));
        assert_eq!(streamed.len(), 2);
        assert_eq!(streamed[0].to, e1.to);
        assert_eq!(streamed[1].to, e2.to);

        let page = storage
            .edges_page(
                EdgeQuery {
                    scope: Some(Scope::Artifact(artifact)),
                    ..Default::default()
                },
                NonZeroU32::new(1).unwrap(),
                None,
            )
            .await
            .expect("first edge page");
        assert_eq!(page.items.len(), 1);
        assert!(page.truncated);
    }

    /// A `contains` edge (family `Contains`, `relation_kind` None) and a
    /// `depends_on` edge (family `DependsOn`, verb `Some`) survive a full
    /// write→read round-trip with BOTH discriminator columns intact — the
    /// empty-string relation_kind sentinel decodes back to `None`.
    #[tokio::test]
    async fn edge_family_and_relation_kind_round_trip() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);

        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        let contains = Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: Tier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        // Same (from, to) as `contains` but a distinct family+verb — must
        // persist as a SEPARATE row (identity now includes both columns).
        let imports = edge_between(&artifact, "a", "b", 1);

        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b]);
        cs.edges = vec![contains, imports];
        apply(&storage, cs).await;

        let mut got: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        got.sort_by_key(|e| e.edge_family.as_str());
        assert_eq!(got.len(), 2, "both edges coexist under distinct identity");
        assert_eq!(got[0].edge_family, EdgeFamily::Contains);
        assert_eq!(got[0].relation_kind, None);
        assert_eq!(got[1].edge_family, EdgeFamily::DependsOn);
        assert_eq!(got[1].relation_kind.as_deref(), Some("imports"));
    }

    /// Wt1 AC5: `Edge.veracity` exists, serializes, and hydrates through real
    /// SQLite. Production edge paths always write `None` (EG1-gated) —
    /// proven by the sibling `imports` edge from the production-shaped
    /// `edge_between` builder reading back `None` — while a test-only
    /// `Some(0.7)` proves the column round-trips a real value faithfully when
    /// EG1 later starts writing it.
    #[tokio::test]
    async fn edge_veracity_column_round_trips_and_production_edges_read_none() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);

        // Test-only `Some(0.7)` on a `contains` edge (identity distinct from
        // the production `imports` edge below).
        let with_verac = Edge {
            from: NodeIdBuilder::new(&artifact).segment("a").build(),
            to: NodeIdBuilder::new(&artifact).segment("b").build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: Tier::Extracted,
            veracity: Some(0.7),
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        with_verac.validate().expect("valid edge");
        // Production-shaped builder — veracity defaults None.
        let prod = edge_between(&artifact, "a", "b", 1);
        assert_eq!(
            prod.veracity, None,
            "production edge builder writes no fact"
        );

        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b]);
        cs.edges = vec![with_verac, prod];
        apply(&storage, cs).await;

        let mut got: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        got.sort_by_key(|e| e.edge_family.as_str());
        assert_eq!(got[0].edge_family, EdgeFamily::Contains);
        assert_eq!(got[0].veracity, Some(0.7), "Some veracity hydrates exactly");
        assert_eq!(got[1].edge_family, EdgeFamily::DependsOn);
        assert_eq!(got[1].veracity, None, "production imports edge reads None");
    }

    /// Read-path fail-loud: a row whose stored family/relation_kind combo the
    /// model rejects (here a `contains` edge carrying a verb — impossible via
    /// `apply`, only reachable through raw corruption) surfaces as
    /// [`SqliteError::CorruptRow`], never as a silently-invalid `Edge`.
    #[tokio::test]
    async fn read_rejects_invalid_family_relation_kind_combo() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let contains = Edge {
            from: NodeIdBuilder::new(&artifact).segment("a").build(),
            to: NodeIdBuilder::new(&artifact).segment("b").build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: Tier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b]);
        cs.edges = vec![contains];
        apply(&storage, cs).await;

        // Corrupt the row out-of-band: a verb on a `contains` edge — a combo
        // `Edge::validate` forbids and `apply` can never produce.
        storage
            .conn
            .execute(
                "UPDATE edges SET relation_kind = 'imports' WHERE edge_family = 'contains'",
                (),
            )
            .await
            .expect("raw corrupt update");

        let err = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .map(|r| r.expect_err("corrupt combo must reject"))
            .next()
            .await
            .expect("one stream item");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    fn spanned_contains(
        artifact: &ArtifactRef,
        to: &str,
        ordinal: u32,
        start: u64,
        end: u64,
    ) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment("a").build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: Tier::Extracted,
            veracity: None,
            span: Some(ContainsSpan {
                ordinal,
                start,
                end,
            }),
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    /// A contains edge's (ordinal, start, end) survives real SQLite exactly,
    /// alongside a spanless sibling that reads back spanless.
    #[tokio::test]
    async fn contains_span_round_trips_through_sqlite() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = ["a", "b", "c"]
            .iter()
            .map(|s| make_node(&artifact, s, 1))
            .collect();
        let spanned = spanned_contains(&artifact, "b", 1, 7, 42);
        let mut spanless = spanned_contains(&artifact, "c", 0, 0, 0);
        spanless.span = None;
        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), nodes);
        cs.edges = vec![spanned.clone(), spanless.clone()];
        apply(&storage, cs).await;

        let mut got: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .map(|r| r.expect("stream item"))
            .collect()
            .await;
        got.sort_by(|l, r| l.to.as_str().cmp(r.to.as_str()));
        assert_eq!(got, vec![spanned, spanless]);
    }

    /// An upgraded table carries no all-or-none CHECK, so the reader itself
    /// must refuse a partial triple.
    #[test]
    fn span_columns_refuse_a_partial_triple() {
        assert!(matches!(span_from_columns(None, None, None), Ok(None)));
        for (o, s, e) in [
            (Some(0), Some(1), None),
            (Some(0), None, Some(1)),
            (None, Some(0), Some(1)),
        ] {
            assert!(
                matches!(span_from_columns(o, s, e), Err(SqliteError::CorruptRow(_))),
                "{o:?} {s:?} {e:?}"
            );
        }
    }

    /// A partial or negative stored span is corruption, never a guessed span.
    #[tokio::test]
    async fn read_rejects_partial_or_negative_span() {
        for corruption in [
            "UPDATE edges SET span_end = NULL",
            "UPDATE edges SET span_start = -1",
            "UPDATE edges SET span_ordinal = 4294967296",
        ] {
            let storage = store().await;
            let artifact = artifact();
            let mut cs = make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![make_node(&artifact, "a", 1), make_node(&artifact, "b", 1)],
            );
            cs.edges = vec![spanned_contains(&artifact, "b", 0, 0, 5)];
            apply(&storage, cs).await;
            match storage.conn.execute(corruption, ()).await {
                // The fresh table's all-or-none CHECK refuses a partial write
                // outright; that is the stronger outcome.
                Err(e) if corruption.contains("NULL") => {
                    assert!(e.to_string().contains("CHECK"), "{e}");
                    continue;
                }
                other => {
                    other.expect("raw corrupt update");
                }
            }
            let err = storage
                .edges(EdgeQuery {
                    scope: Some(Scope::Artifact(artifact)),
                    ..Default::default()
                })
                .map(|r| r.expect_err("corrupt span must reject"))
                .next()
                .await
                .expect("one stream item");
            assert!(
                matches!(err, SqliteError::CorruptRow(_)),
                "{corruption}: {err:?}"
            );
        }
    }

    /// Forward-only versioning is keyed on the new
    /// `(from, to, edge_family, relation_kind)` identity: rewriting the SAME
    /// depends_on edge at a later version closes the prior window, and an
    /// `at` (as_of) read still resolves the historical row.
    #[tokio::test]
    async fn edge_time_travel_survives_family_split() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b]);
        cs.edges = vec![edge_between(&artifact, "a", "b", 1)];
        apply(&storage, cs).await;

        // v2 of the SAME edge identity (confidence bumped) closes v1's window.
        let mut v2 = edge_between(&artifact, "a", "b", 2);
        v2.confidence = 0.5;
        let a2 = make_node(&artifact, "a", 2);
        let b2 = make_node(&artifact, "b", 2);
        let mut cs2 = make_changeset(Scope::Artifact(artifact.clone()), vec![a2, b2]);
        cs2.edges = vec![v2];
        apply(&storage, cs2).await;

        let head: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("head"))
            .collect()
            .await;
        assert_eq!(head.len(), 1, "HEAD sees exactly one open row");
        assert!((head[0].confidence - 0.5).abs() < f32::EPSILON);

        let historical: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
                ..Default::default()
            })
            .map(|r| r.expect("as_of"))
            .collect()
            .await;
        assert_eq!(historical.len(), 1, "at(1) resolves the closed v1 row");
        assert!((historical[0].confidence - 0.9).abs() < f32::EPSILON);
        assert_eq!(historical[0].relation_kind.as_deref(), Some("imports"));
    }

    /// The poll marker includes both tables when all rows are live.
    #[tokio::test]
    async fn graph_head_reports_open_counts_and_max_snapshot() {
        let storage = store().await;
        let artifact = artifact();
        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let e = edge_between(&artifact, "a", "b", 1);
        let mut cs = make_changeset(Scope::Artifact(artifact.clone()), vec![a, b]);
        cs.edges = vec![e];
        apply(&storage, cs).await;

        let head = storage
            .graph_head(Some(Scope::Artifact(artifact)))
            .await
            .expect("graph_head");
        assert_eq!(head.node_count, 2);
        assert_eq!(head.edge_count, 1);
        assert_eq!(head.max_snapshot, 1);
    }

    #[tokio::test]
    async fn head_changes_uses_the_scope_update_not_the_nested_zero_row_delete() {
        let storage = store().await;
        let art = artifact();
        let scope = Scope::Artifact(art.clone());
        // First UPDATE misses, so changes() must allow the scope INSERT.
        // Second UPDATE hits. Its total trigger ends with a DELETE matching
        // zero rows: using that zero would try to insert the same key again.
        for (name, expected) in [("first", 1), ("second", 2)] {
            apply(
                &storage,
                make_changeset(scope.clone(), vec![make_node(&art, name, 1)]),
            )
            .await;
            for key in [None, Some(scope.clone())] {
                assert_eq!(storage.graph_head(key).await.unwrap().node_count, expected);
            }
            storage.check_corpus_head_counts().await.unwrap();
        }
    }

    #[tokio::test]
    async fn graph_head_counts_live_edges_but_takes_max_from_all_open_rows() {
        use hylla_storage::Storage;

        enum OtherScope {
            None,
            ForeignTarget,
            OverlappingIds,
        }
        for (case, closed, other, scoped, global) in [
            (
                "closed source",
                [true, false],
                OtherScope::None,
                (3, 1, 2),
                (3, 1, 2),
            ),
            (
                "closed target",
                [false, true],
                OtherScope::None,
                (3, 1, 2),
                (3, 1, 2),
            ),
            (
                "both endpoints closed",
                [true, true],
                OtherScope::None,
                (2, 1, 2),
                (2, 1, 2),
            ),
            (
                "unbound foreign target",
                [false, false],
                OtherScope::ForeignTarget,
                (4, 2, 2),
                (4, 2, 2),
            ),
            (
                "same logical IDs in another scope",
                [false, true],
                OtherScope::OverlappingIds,
                (3, 1, 2),
                (5, 2, 7),
            ),
        ] {
            let storage = store().await;
            let art = artifact();
            let scope = Scope::Artifact(art.clone());
            let branch = ArtifactRef::new(art.artifact_id.as_str(), "main/topic").unwrap();
            let branch_scope = Scope::Artifact(branch.clone());
            let close = |mut node: Node| {
                node.version = node.version.close(Snapshot::new(4)).unwrap();
                node
            };
            let mut edge = edge_between(&art, "topic/source", "topic/target", 2);
            let mut nodes = vec![make_node(&art, "a", 1), make_node(&art, "b", 1)];
            nodes.extend(
                ["topic/source", "topic/target"]
                    .into_iter()
                    .zip(closed)
                    .map(|(id, closed)| {
                        let node = make_node(&art, id, 1);
                        if closed { close(node) } else { node }
                    }),
            );
            match other {
                OtherScope::None => {}
                OtherScope::ForeignTarget => {
                    let target = close(make_node(&branch, "foreign", 1));
                    edge.to = target.core.id.clone();
                    apply(&storage, make_changeset(branch_scope, vec![target])).await;
                }
                OtherScope::OverlappingIds => {
                    // The slash in the branch makes the rendered IDs equal, not the scopes.
                    let source = make_node(&branch, "source", 1);
                    let target = make_node(&branch, "target", 1);
                    assert_eq!(source.core.id, edge.from);
                    assert_eq!(target.core.id, edge.to);
                    let mut changes = make_changeset(branch_scope, vec![source, target]);
                    changes
                        .edges
                        .push(edge_between(&branch, "source", "target", 7));
                    apply(&storage, changes).await;
                }
            }
            // The older live edge remains even when the newer edge loses both endpoints.
            let mut changes = make_changeset(scope.clone(), nodes);
            changes.edges = vec![edge_between(&art, "a", "b", 1), edge];
            apply(&storage, changes).await;

            for (label, scope, expected) in
                [("scoped", Some(scope), scoped), ("global", None, global)]
            {
                let head = Storage::graph_head(&storage, scope)
                    .await
                    .expect("graph head");
                assert_eq!(
                    (head.node_count, head.edge_count, head.max_snapshot),
                    expected,
                    "{case}: {label}"
                );
            }
        }
    }

    #[tokio::test]
    async fn latest_open_snapshot_follows_nodes_and_edges_only_in_scope() {
        use hylla_storage::Storage;

        let storage = store().await;
        let art = artifact();
        let scope = Scope::Artifact(art.clone());
        let other = ArtifactRef::new("github.com/example/other", "main").unwrap();
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(other.clone()),
                vec![make_node(&other, "a", 9)],
            ),
        )
        .await;
        assert_eq!(
            Storage::latest_open_snapshot(&storage, &scope)
                .await
                .unwrap(),
            0
        );
        for (stamp, nodes, edges) in [
            (
                1,
                vec![make_node(&art, "a", 1), make_node(&art, "b", 1)],
                vec![],
            ),
            (2, vec![], vec![edge_between(&art, "a", "b", 2)]),
            (3, vec![make_node(&art, "c", 3)], vec![]),
        ] {
            let mut changes = make_changeset(scope.clone(), nodes);
            changes.edges = edges;
            apply(&storage, changes).await;
            assert_eq!(
                Storage::latest_open_snapshot(&storage, &scope)
                    .await
                    .unwrap(),
                stamp
            );
        }
    }

    #[tokio::test]
    async fn latest_open_snapshot_matches_graph_head_across_windows_and_scopes() {
        use hylla_storage::Storage;

        let storage = store().await;
        let main = ArtifactRef::new("github.com/example/one", "main").unwrap();
        let branch = ArtifactRef::new("github.com/example/one", "topic").unwrap();
        let other = ArtifactRef::new("github.com/example/two", "main").unwrap();
        let committed = |band| Snapshot::committed(band).unwrap();
        let working = Snapshot::working(5, 1).unwrap();
        for (label, art, start, end) in [
            ("empty", &main, None, None),
            ("other branch", &branch, Some(committed(8)), None),
            ("other artifact", &other, Some(committed(9)), None),
            ("only closed", &main, Some(committed(1)), Some(committed(2))),
            ("open beside closed", &main, Some(committed(2)), None),
            ("newest open", &main, Some(committed(3)), None),
            (
                "newest closed again",
                &main,
                Some(committed(3)),
                Some(committed(4)),
            ),
            ("working", &main, Some(working), None),
        ] {
            if start == Some(working) {
                use hylla_test_support::fixtures::make_located_node;
                let hash = "ef46db3751d8e999";
                let seed = make_located_node(art, "edit.rs", committed(5).value(), hash);
                apply(
                    &storage,
                    make_changeset(seed.core.scope.clone(), vec![seed]),
                )
                .await;
                storage
                    .advance_working(hylla_storage::WorkingAdvance {
                        node: make_located_node(art, "edit.rs", 0, hash),
                        expected_snapshot: committed(5),
                        expected_region_hash: hylla_model::HashHex::parse(hash).unwrap(),
                    })
                    .await
                    .unwrap();
            } else if let Some(start) = start {
                let name = format!("item{}", start.value());
                let mut node = make_node(art, &name, start.value());
                let mut edge = edge_between(art, &name, "target", start.value());
                if let Some(end) = end {
                    node.version = node.version.close(end).unwrap();
                    edge.version = edge.version.close(end).unwrap();
                }
                let mut changes = make_changeset(Scope::Artifact(art.clone()), vec![node]);
                changes.edges.push(edge);
                apply(&storage, changes).await;
            }
            for scope in [&main, &branch, &other].map(|a| Scope::Artifact(a.clone())) {
                let head = storage.graph_head(Some(scope.clone())).await.unwrap();
                assert_eq!(
                    Storage::latest_open_snapshot(&storage, &scope)
                        .await
                        .unwrap(),
                    head.max_snapshot,
                    "{label}: {scope:?}"
                );
            }
        }
    }

    /// The F1 contract: an ingest BETWEEN two `graph_head` calls moves both the
    /// counts and `max_snapshot`, and with no write in between the marker is
    /// byte-identical (a stable poll skips the expensive `graph_view`
    /// refetch).
    #[tokio::test]
    async fn graph_head_moves_on_ingest_and_is_stable_without_writes() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "a", 1)]),
        )
        .await;
        let before = storage.graph_head(Some(scope.clone())).await.expect("head");
        assert_eq!(before.node_count, 1);
        assert_eq!(before.max_snapshot, 1);

        // A forward ingest of a new identity at snapshot 2.
        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "b", 2)]),
        )
        .await;
        let after = storage.graph_head(Some(scope.clone())).await.expect("head");
        assert_eq!(after.node_count, 2, "count grew");
        assert_eq!(after.max_snapshot, 2, "max_snapshot advanced");
        assert_ne!(before, after, "an ingest moves the marker");

        // No write between two polls ⇒ identical marker (stable poll).
        let steady = storage.graph_head(Some(scope)).await.expect("head");
        assert_eq!(after, steady, "steady state repeats the same marker");
    }

    #[tokio::test]
    async fn graph_head_does_no_aggregate_work_on_unchanged_file_polls() {
        let dir = tempfile::tempdir().expect("temporary corpus directory");
        let path = dir.path().join("corpus.db");
        let storage = SqliteStorage::open_local_waiting(&path).await;
        storage.ensure_schema().await.expect("create corpus schema");
        let independent = SqliteStorage::open_local_waiting(&path).await;

        // Declared contention routes every poll to this handle's one persistent reader.
        let query_only: bool = storage
            .conn
            .with_read(|conn| Ok(conn.pragma_query_value(None, "query_only", |row| row.get(0))?))
            .await
            .expect("read connection mode");
        assert!(query_only, "polls must not use the writer connection");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let other = ArtifactRef::new(artifact.artifact_id.as_str(), "other").unwrap();
        let mut off_scope = make_changeset(
            Scope::Artifact(other.clone()),
            vec![make_node(&other, "a", 9), make_node(&other, "b", 9)],
        );
        off_scope.edges.push(edge_between(&other, "a", "b", 9));
        apply(&storage, off_scope).await;

        let mut seed = make_changeset(
            scope.clone(),
            vec![make_node(&artifact, "a", 1), make_node(&artifact, "b", 1)],
        );
        seed.edges.push(edge_between(&artifact, "a", "b", 1));
        let local = make_changeset(scope.clone(), vec![make_node(&artifact, "c", 2)]);
        let mut external = make_changeset(scope.clone(), vec![]);
        external.edges.push(edge_between(&artifact, "a", "c", 3));

        let poll = || async {
            let before = storage.reader_vm_step_count();
            let head = hylla_storage::Storage::graph_head(&storage, Some(scope.clone()))
                .await
                .expect("scoped graph head");
            (head, storage.reader_vm_step_count() - before)
        };
        let mut unchanged_steps = [0; 3];
        for ((label, writer, changes, (node_count, edge_count, max_snapshot)), steady) in [
            ("cold read", &storage, seed, (2, 1, 1)),
            ("own writer commit", &storage, local, (3, 1, 2)),
            ("independent commit", &independent, external, (3, 2, 3)),
        ]
        .into_iter()
        .zip(&mut unchanged_steps)
        {
            apply(writer, changes).await;
            let expected = GraphHead {
                node_count,
                edge_count,
                max_snapshot,
            };
            let (head, steps) = poll().await;
            assert_eq!(head, expected, "{label}");
            assert!(steps > 0, "{label}: expected real aggregate VM steps");

            for _ in 0..3 {
                let (same_head, steps) = poll().await;
                assert_eq!(same_head, head, "unchanged poll after {label}");
                *steady += steps;
            }
        }
        assert_eq!(
            unchanged_steps,
            [0, 0, 0],
            "unchanged polls must run no graph head aggregates (cold, own writer, independent)"
        );
    }

    /// A CLOSED history row (a re-ingested identity's prior window) never
    /// inflates the count — `graph_head` aggregates the OPEN window only,
    /// distinguishing it from a blunt whole-table scan and locking that a poll
    /// marker tracks live HEAD, not accumulated history.
    #[tokio::test]
    async fn graph_head_counts_only_the_open_window() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // v1 then v2 of the SAME identity: apply closes v1's window at 2.
        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "thing", 1)]),
        )
        .await;
        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "thing", 2)]),
        )
        .await;

        let head = storage.graph_head(Some(scope)).await.expect("head");
        assert_eq!(head.node_count, 1, "closed v1 row excluded, only open v2");
        assert_eq!(head.max_snapshot, 2, "open window's version_start");
    }

    #[tokio::test]
    async fn graph_head_upgrades_an_existing_corpus_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corpus.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage.ensure_schema().await.unwrap();
        large_view_of(&storage, 4, 4, false).await;
        storage
            .conn
            .execute_batch(
                "UPDATE nodes SET snapshot_end=3 WHERE uuid=(SELECT uuid FROM temp.n WHERE i=0);
            DROP TABLE IF EXISTS corpus_head_counts;",
            )
            .await
            .unwrap();
        drop(storage);
        let early = SqliteStorage::open_read_only(&path).await.unwrap();
        let err = early
            .graph_head(None)
            .await
            .expect_err("old file needs a writer");
        assert!(
            err.to_string().contains("hylla search <word> --limit 1"),
            "{err}"
        );
        drop(early);
        let writer = SqliteStorage::open_local(&path).await.unwrap();
        writer.ensure_schema().await.unwrap();
        writer.ensure_schema().await.unwrap();
        let reader = SqliteStorage::open_read_only(&path).await.unwrap();
        for scope in [None, Some(Scope::Artifact(artifact()))] {
            let head = reader.graph_head(scope).await.unwrap();
            assert_eq!(
                (head.node_count, head.edge_count, head.max_snapshot),
                (3, 2, 1)
            );
        }
    }

    #[tokio::test]
    async fn graph_head_unchanged_hub_upsert_skips_incident_edges() {
        let mut costs = Vec::new();
        for degree in [1, 100, 10_000] {
            let storage = store().await;
            let art = artifact();
            let mut changes = make_changeset(
                Scope::Artifact(art.clone()),
                vec![make_node(&art, "hub", 1)],
            );
            let hub = changes.nodes[0].core.id.to_string();
            for n in 0..degree {
                let leaf = format!("leaf{n}");
                changes.nodes.push(make_node(&art, &leaf, 1));
                changes.edges.push(edge_between(&art, "hub", &leaf, 1));
            }
            apply(&storage, changes).await;
            let layout = storage.layout();
            let cost = storage.conn.with_conn(move |conn| {
                let tx = conn.transaction()?;
                let steps = |sql: &str, params: &[&dyn rusqlite::ToSql]| -> Result<i32, SqliteError> {
                    let mut stmt = tx.prepare(sql)?;
                    assert!(stmt.execute(params)? > 0);
                    Ok(stmt.get_status(rusqlite::StatementStatus::VmStep))
                };
                let id = art.artifact_id.as_str();
                let branch = art.branch.as_str();
                let null = rusqlite::types::Null;
                let upsert = steps(crate::node_rows::NODE_UPSERT_SQL, &[&"artifact", &id, &branch, &hub, &"code.Function", &"hub", &null, &null, &1, &null, &null, &null, &null, &null, &null, &null, &0, &null, &null, &0])?;
                tx.execute_batch("SAVEPOINT before_close")?;
                let close = steps("UPDATE nodes SET snapshot_end=2 WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 AND snapshot_start=1", &[&id,&branch,&hub])?;
                tx.execute_batch("ROLLBACK TO before_close")?;
                let bound: &[&dyn rusqlite::ToSql] = &[&2, &id, &branch];
                let delete = steps(crate::node_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),bound)?
                    + steps(crate::edge_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),bound)?;
                tx.execute_batch("ROLLBACK TO before_close")?;
                let edges_first = steps(crate::edge_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),bound)?
                    + steps(crate::node_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),bound)?;
                tx.commit()?;
                Ok((upsert,close,delete,edges_first))
            }).await.unwrap();
            eprintln!("degree={degree} VM steps (upsert,close,nodes first,edges first)={cost:?}");
            storage.check_corpus_head_counts().await.unwrap();
            costs.push(cost.0);
        }
        assert_eq!(costs, vec![costs[0]; 3]);
    }

    #[tokio::test]
    async fn graph_head_uncached_work_is_bounded_with_history() {
        let storage = store().await;
        large_view_of(&storage, 2048, 2048, false).await;
        let mut work = Vec::new();
        for closed in [0, 1024] {
            if closed != 0 {
                storage.conn.execute_batch("UPDATE nodes SET snapshot_end=2 WHERE uuid IN (SELECT uuid FROM temp.n WHERE i<1024)").await.unwrap();
            }
            for scope in [None, Some(Scope::Artifact(artifact()))] {
                let before = storage.reader_vm_step_count();
                let head = storage.graph_head(scope).await.unwrap();
                let steps = storage.reader_vm_step_count() - before;
                work.push(steps);
                assert_eq!(
                    (head.node_count, head.edge_count, head.max_snapshot),
                    if closed == 0 {
                        (2048, 2048, 1)
                    } else {
                        (1024, 1023, 1)
                    }
                );
            }
        }
        eprintln!("uncached HEAD global/scoped before and after closes: {work:?}");
        assert!(work.iter().all(|&v| (1..500).contains(&v)), "{work:?}");
    }

    #[tokio::test]
    async fn graph_head_missing_binding_is_not_an_unbound_endpoint() {
        let storage = store().await;
        large_view_of(&storage, 2, 2, false).await;
        storage.conn.execute_batch("UPDATE edges SET to_row=CASE WHEN from_row=(SELECT uuid FROM temp.n WHERE i=0) THEN 'missing' END").await.unwrap();
        assert_eq!(storage.graph_head(None).await.unwrap().edge_count, 1);
    }

    #[tokio::test]
    async fn graph_head_tracks_self_loop_reopen_rollback_and_delete() {
        let storage = store().await;
        large_view_of(&storage, 1, 1, false).await;
        for (change, visible) in [
            ("BEGIN; DELETE FROM nodes; ROLLBACK;", 1),
            ("UPDATE nodes SET snapshot_end=2", 0),
            ("UPDATE nodes SET snapshot_end=NULL", 1),
            ("DELETE FROM nodes", 0),
        ] {
            storage.conn.execute_batch(change).await.unwrap();
            for scope in [None, Some(Scope::Artifact(artifact()))] {
                let head = storage.graph_head(scope).await.unwrap();
                assert_eq!(
                    (head.node_count, head.edge_count),
                    (visible, visible),
                    "{change}"
                );
            }
            storage.check_corpus_head_counts().await.unwrap();
        }
    }

    #[tokio::test]
    async fn graph_head_reader_refuses_missing_trigger_until_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage
            .conn
            .execute_batch("DROP TRIGGER head_edges_INSERT")
            .await
            .unwrap();
        let reader = SqliteStorage::open_read_only(&path).await.unwrap();
        assert!(matches!(
            reader.check_graph_reader_schema().await,
            Err(SqliteError::HeadCountsMissing)
        ));
        storage.ensure_schema().await.unwrap();
        reader.check_graph_reader_schema().await.unwrap();
        reader.check_corpus_head_counts().await.unwrap();
    }

    #[tokio::test]
    async fn graph_head_follows_edge_scope_relink_and_close_by_upsert() {
        let store = store().await;
        large_view_of(&store, 4, 4, false).await;
        let scope = Scope::Artifact(artifact());
        for (change, local, global) in [
            ("UPDATE edges SET branch='other' WHERE from_row=(SELECT uuid FROM temp.n WHERE i=0)",3,4),
            ("UPDATE nodes SET snapshot_end=2 WHERE uuid IN (SELECT uuid FROM temp.n WHERE i<2)",1,1),
            ("UPDATE edges SET from_row=(SELECT uuid FROM temp.n WHERE i=2), to_row=NULL WHERE branch='other'",1,2),
            ("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,
                 confidence,confidence_tier,snapshot_start,snapshot_end)
              SELECT scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,
                 confidence,confidence_tier,snapshot_start,3 FROM edges WHERE branch='other'
              ON CONFLICT DO UPDATE SET snapshot_end=excluded.snapshot_end",1,1),
        ] {
            store.conn.execute_batch(change).await.unwrap();
            assert_eq!(store.graph_head(Some(scope.clone())).await.unwrap().edge_count, local, "{change}");
            assert_eq!(store.graph_head(None).await.unwrap().edge_count, global, "{change}");
            store.check_corpus_head_counts().await.unwrap();
        }
    }

    #[tokio::test]
    async fn graph_head_read_only_doctor_reports_drift() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.db");
        let storage = SqliteStorage::open_local(&path).await.unwrap();
        storage.ensure_schema().await.unwrap();
        large_view_of(&storage, 3, 3, false).await;
        let reader = SqliteStorage::open_read_only(&path).await.unwrap();
        reader.check_corpus_head_counts().await.unwrap();
        storage
            .conn
            .execute_batch("UPDATE corpus_head_counts SET edge_count=4 WHERE scope_kind='artifact'")
            .await
            .unwrap();
        let err = reader.check_corpus_head_counts().await.unwrap_err();
        assert!(err.to_string().contains("HEAD count drift"), "{err}");
    }

    /// An empty scope is an all-zero marker (`COALESCE(MAX, 0)`), never a
    /// `NULL`/error.
    #[tokio::test]
    async fn graph_head_on_empty_scope_is_zero() {
        let storage = store().await;
        let head = storage
            .graph_head(Some(Scope::Artifact(artifact())))
            .await
            .expect("head");
        assert_eq!(head.node_count, 0);
        assert_eq!(head.edge_count, 0);
        assert_eq!(head.max_snapshot, 0);
    }

    #[tokio::test]
    async fn nodes_page_rejects_a_foreign_cursor() {
        let storage = store().await;
        let q = NodeQuery::default();
        let err = storage
            .nodes_page(q, NonZeroU32::new(1).unwrap(), Some(Cursor::new("bogus")))
            .await
            .unwrap_err();
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// Which read the racing task issues against the half-revised node.
    #[derive(Clone, Copy)]
    enum RacingRead {
        GetNode,
        Stream,
    }

    /// Head `snapshot_start`s the read returned for the one revised identity.
    async fn racing_read(
        storage: &SqliteStorage,
        read: RacingRead,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<i64>, SqliteError> {
        match read {
            RacingRead::GetNode => storage
                .get_node(scope, id)
                .await
                .map(|n| vec![n.version.snapshot_start.value()]),
            RacingRead::Stream => {
                let q = NodeQuery {
                    scope: Some(scope.clone()),
                    ..Default::default()
                };
                storage
                    .nodes(q)
                    .map(|r| r.map(|n| n.version.snapshot_start.value()))
                    .collect::<Vec<_>>()
                    .await
                    .into_iter()
                    .collect()
            }
        }
    }

    /// One handle, two tasks. Task A revises a node the way `apply` does —
    /// close the open window, then insert the successor — and parks between
    /// the two statements while task B reads. B shares A's connection, so a
    /// read that did not wait its turn would run inside A's open transaction
    /// and find no open row. Many rounds, because one lucky schedule proves
    /// nothing.
    async fn a_read_never_sees_a_half_revised_node(read: RacingRead) {
        const ROUNDS: i64 = 40;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        apply(
            &storage,
            make_changeset(scope.clone(), vec![make_node(&artifact, "revised", 1)]),
        )
        .await;
        let id = NodeIdBuilder::new(&artifact).segment("revised").build();
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        let key = (
            scope_kind.to_owned(),
            artifact_id.to_owned(),
            branch.to_owned(),
            id.as_str().to_owned(),
        );

        for round in 0..ROUNDS {
            let prior = round + 1;
            let next = round + 2;
            let (paused_tx, paused_rx) = tokio::sync::oneshot::channel();
            let (resume_tx, resume_rx) = std::sync::mpsc::channel::<()>();

            let writer = storage.clone();
            let wkey = key.clone();
            let task_a = tokio::spawn(async move {
                writer
                    .conn
                    .with_conn_once(move |conn| {
                        let tx = conn.transaction_with_behavior(
                            rusqlite::TransactionBehavior::Immediate,
                        )?;
                        let (sk, aid, br, nid) = wkey;
                        tx.execute(
                            &format!("UPDATE nodes SET snapshot_end = ?5
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND {open}", open = open_sql("")),
                            (sk.as_str(), aid.as_str(), br.as_str(), nid.as_str(), next),
                        )?;
                        paused_tx.send(()).expect("announce pause");
                        resume_rx
                            .recv_timeout(std::time::Duration::from_secs(60))
                            .expect("resume");
                        tx.execute(
                            "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                         file_path, locator_json, snapshot_start, enrichment_json,
                         enrichment_status, review_due, review_pass, content, veracity,
                         embedding_rejected)
                     SELECT scope_kind, artifact_id, branch, node_id, kind, name,
                         file_path, locator_json, ?5, enrichment_json,
                         enrichment_status, review_due, review_pass, content, veracity,
                         embedding_rejected
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND snapshot_end = ?5",
                            (sk.as_str(), aid.as_str(), br.as_str(), nid.as_str(), next),
                        )?;
                        tx.commit()?;
                        Ok(())
                    })
                    .await
                    .expect("revision");
            });

            paused_rx.await.expect("writer paused mid-revision");
            let reader = storage.clone();
            let (rscope, rid) = (scope.clone(), id.clone());
            let mut task_b =
                tokio::spawn(async move { racing_read(&reader, read, &rscope, &rid).await });
            // Room for a read that jumped its turn to run inside A's open
            // transaction.
            let early = tokio::time::timeout(std::time::Duration::from_millis(30), &mut task_b)
                .await
                .ok();
            resume_tx.send(()).expect("resume writer");
            task_a.await.expect("writer task");
            let seen = match early {
                Some(joined) => joined.expect("reader task"),
                None => task_b.await.expect("reader task"),
            };

            let seen = seen.unwrap_or_else(|e| {
                panic!("round {round}: read observed an open transaction: {e}")
            });
            assert_eq!(
                seen.len(),
                1,
                "round {round}: exactly one head row, got {seen:?}"
            );
            assert!(
                seen[0] == prior || seen[0] == next,
                "round {round}: read {seen:?}, committed states are {prior} and {next}"
            );
        }
    }

    /// A gate held across the whole drain would deadlock a caller that writes
    /// through the same handle before finishing its stream.
    #[tokio::test]
    async fn a_write_through_the_handle_completes_while_a_stream_is_undrained() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        apply(
            &storage,
            make_changeset(scope.clone(), make_many_nodes(&artifact, 3, 1)),
        )
        .await;
        let mut stream = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        stream.next().await.expect("first row").expect("decode");

        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            storage.apply(make_changeset(
                scope,
                vec![make_node(&artifact, "written_mid_drain", 2)],
            )),
        )
        .await
        .expect("a write must not wait on an undrained stream")
        .expect("apply");
        let rest = stream.collect::<Vec<_>>().await;
        assert!(rest.iter().all(Result::is_ok), "drain resumes: {rest:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_node_never_sees_another_tasks_open_revision() {
        a_read_never_sees_a_half_revised_node(RacingRead::GetNode).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn nodes_stream_never_sees_another_tasks_open_revision() {
        a_read_never_sees_a_half_revised_node(RacingRead::Stream).await;
    }

    fn chunk(rows: u32) -> NonZeroU32 {
        NonZeroU32::new(rows).expect("nonzero chunk")
    }

    /// Reading one node's history reads that node's versions up to the pin and nothing
    /// else, on the real adapter, through the trait as a caller does. A chunk boundary
    /// inside a run of versions drops nothing, and an uncommitted version never shows.
    #[tokio::test]
    async fn named_node_versions_stop_at_the_pin_and_read_nothing_else() {
        use futures::TryStreamExt;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let band = |n| Snapshot::committed(n).expect("a band");
        for (n, keys) in [
            (1, &["named", "second", "unnamed"][..]),
            (2, &["named", "unnamed"][..]),
            (3, &["named"][..]),
        ] {
            let nodes = keys
                .iter()
                .map(|key| make_node(&artifact, key, band(n).value()))
                .collect();
            storage
                .apply(make_changeset(scope.clone(), nodes))
                .await
                .expect("a version");
        }
        let id = |key: &str| NodeIdBuilder::new(&artifact).segment(key).build();
        let working = make_node(
            &artifact,
            "working",
            Snapshot::working(2, 1).expect("a working pin").value(),
        );
        storage
            .seed_raw(make_changeset(scope.clone(), vec![working]))
            .await
            .expect("working fixture");
        let requested = [
            id("second"),
            id("named"),
            id("absent"),
            id("named"),
            id("working"),
        ];
        let windows = |rows: Vec<Node>| -> Vec<(NodeId, Snapshot, Option<Snapshot>)> {
            rows.into_iter()
                .map(|row| {
                    (
                        row.core.id,
                        row.version.snapshot_start,
                        row.version.snapshot_end,
                    )
                })
                .collect()
        };

        let before = storage.reader_payload_row_count();
        let at_two: Vec<Node> =
            hylla_storage::Storage::node_versions_by_ids_at(&storage, &scope, &requested, band(2))
                .try_collect()
                .await
                .expect("through the trait");
        assert_eq!(
            storage.reader_payload_row_count() - before,
            3,
            "only the named rows are read"
        );
        assert_eq!(
            windows(at_two),
            [
                (id("named"), band(1), Some(band(2))),
                (id("named"), band(2), Some(band(3))),
                (id("second"), band(1), None),
            ],
            "a later version is left out, and a window it closed still says so"
        );

        let at_three = drain(storage.node_versions_by_ids_at(&scope, &requested, band(3))).await;
        assert_eq!(at_three.len(), 4, "control: the later version is there");
        for rows in [1, 2, 3] {
            let chunked = drain(storage.node_versions_by_ids_chunked(
                &scope,
                &requested,
                band(3),
                chunk(rows),
            ))
            .await;
            assert_eq!(chunked, at_three, "{rows} rows a statement");
        }
        assert!(
            drain(storage.node_versions_by_ids_at(&scope, &[], band(3)))
                .await
                .is_empty(),
            "no id, no row"
        );
    }

    /// The history read of named ids, built as the read builds it, so a test can measure
    /// its statements. A test that does this also holds it to what the read really issued.
    fn named_versions_read(
        layout: Layout,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> KeysetRead {
        let mut read = node_keyset_read(
            layout,
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::AtOrBefore(at)),
                ..Default::default()
            },
            NODE_COLUMNS,
        );
        read.restrict_to_identities(ids);
        read
    }

    /// `snapshot_start <= ?` lets the planner reach for the index on when a row opened,
    /// which costs every row the board has written by the pin. Each statement the real
    /// read issues, the first and a resumed one, seeks the primary key by id instead, with
    /// and without stats. The one scan left is of the caller's own list of ids.
    #[tokio::test]
    async fn named_node_versions_statements_seek_the_primary_key_and_hold_no_temp_object() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let band = |n| Snapshot::committed(n).expect("a band");
        let keys = ["one", "two", "three", "four"];
        for n in 1..=3 {
            let nodes = keys
                .iter()
                .map(|key| make_node(&artifact, key, band(n).value()))
                .collect();
            storage
                .apply(make_changeset(scope.clone(), nodes))
                .await
                .expect("a version");
        }
        let ids: Vec<NodeId> = keys
            .iter()
            .map(|key| NodeIdBuilder::new(&artifact).segment(*key).build())
            .collect();
        take_issued_statements();
        take_issued_params();
        let rows =
            drain(storage.node_versions_by_ids_chunked(&scope, &ids, band(3), chunk(5))).await;
        assert_eq!(rows.len(), ids.len() * 3, "every version of every id");
        let statements = take_issued_statements();
        let params = take_issued_params();
        assert!(statements.len() >= 2, "a resumed statement: {statements:?}");
        assert_eq!(statements.len(), params.len());

        for analyzed in [false, true] {
            let populated = populated_facts_store(analyzed).await;
            for (sql, bound) in statements.iter().zip(&params) {
                let plan = plan_of(&populated, sql.clone(), bound.clone()).await;
                let what = format!("{sql} analyzed={analyzed}");
                let on_the_board: Vec<String> = plan
                    .iter()
                    .filter(|step| !step.starts_with("SCAN json_each"))
                    .cloned()
                    .collect();
                assert_no_whole_table_or_temp_object(&on_the_board, &what);
                assert_plan_holds(
                    &plan,
                    &["SEARCH nodes", "sqlite_autoindex_nodes", "node_id=?"],
                    &what,
                );
            }
        }
    }

    /// A read of named ids with several versions each costs those versions, on a board
    /// many times their size, with and without stats. The control forces the index on when
    /// a row opened, which the plan refuses: the same read then passes the bound, so the
    /// bound can catch it, and payload counts alone would not, since both return one count.
    #[tokio::test]
    async fn named_node_versions_cost_stays_on_the_named_rows() {
        const IDS: usize = 64;
        const VERSIONS: i64 = 8;
        const OTHER_ROWS: usize = 32_768;
        const MOST_VM_STEPS: i32 = 100_000;

        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let band = |n| Snapshot::committed(n).expect("a band");
        let keys: Vec<String> = (0..IDS).map(|n| format!("named-{n:03}")).collect();
        let mut first: Vec<Node> = (0..OTHER_ROWS)
            .map(|n| make_node(&artifact, &format!("other-{n:06}"), band(1).value()))
            .collect();
        first.extend(
            keys.iter()
                .map(|key| make_node(&artifact, key, band(1).value())),
        );
        storage
            .apply(make_changeset(scope.clone(), first))
            .await
            .expect("the board");
        for n in 2..=VERSIONS {
            let nodes = keys
                .iter()
                .map(|key| make_node(&artifact, key, band(n).value()))
                .collect();
            storage
                .apply(make_changeset(scope.clone(), nodes))
                .await
                .expect("a version");
        }
        let ids: Vec<NodeId> = keys
            .iter()
            .map(|key| NodeIdBuilder::new(&artifact).segment(key.as_str()).build())
            .collect();
        let at = band(VERSIONS);
        let rows = IDS * usize::try_from(VERSIONS).expect("small");

        take_issued_statements();
        let read = drain(storage.node_versions_by_ids_at(&scope, &ids, at)).await;
        assert_eq!(read.len(), rows);
        let (rebuilt, _) = named_versions_read(Layout::NullOpen, &scope, &ids, at)
            .chunk_sql(None, 256)
            .expect("chunk");
        assert_eq!(
            take_issued_statements().first(),
            Some(&rebuilt),
            "what is measured here is what the read issues"
        );

        for analyzed in [false, true] {
            if analyzed {
                storage.conn.execute_batch("ANALYZE;").await.expect("stats");
            }
            let (count, steps) = drain_counting_vm_steps(
                &storage,
                named_versions_read(Layout::NullOpen, &scope, &ids, at),
                row_to_node,
            )
            .await;
            assert_eq!(count, rows, "analyzed={analyzed}");
            assert!(
                steps < MOST_VM_STEPS,
                "the named read used {steps} VM steps, analyzed={analyzed}"
            );

            let mut forced = named_versions_read(Layout::NullOpen, &scope, &ids, at);
            forced.table = "nodes INDEXED BY idx_nodes_opened";
            let (count, steps) = drain_counting_vm_steps(&storage, forced, row_to_node).await;
            assert_eq!(count, rows, "control: the same rows, analyzed={analyzed}");
            assert!(
                steps > MOST_VM_STEPS,
                "control: the whole board's cost must pass the bound, not {steps} VM steps"
            );
        }
    }

    /// Statements a drain of `rows` at `chunk_rows` issues: every full chunk,
    /// then the short one that ends it — empty when the rows divide evenly.
    fn statements_for(rows: usize, chunk_rows: u32) -> usize {
        rows / chunk_rows as usize + 1
    }

    async fn drain<T: std::fmt::Debug>(
        stream: BoxStream<'static, Result<T, SqliteError>>,
    ) -> Vec<T> {
        stream
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .expect("drain")
    }

    /// A stream whose chunks are smaller than the fixture yields exactly the
    /// rows a page walk does, in the same order — at a chunk that does not
    /// divide the rows, one that does (so the last chunk is empty), and one row
    /// per chunk. The statement count proves the chunks were real: a single
    /// statement would give the same rows.
    #[tokio::test]
    async fn a_stream_chunked_smaller_than_the_fixture_equals_the_drained_pages() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        const NODES: usize = 23;
        let edges: Vec<Edge> = (0..11)
            .map(|i| edge_between(&artifact, &format!("fn_{i}"), &format!("fn_{}", i + 1), 1))
            .collect();
        apply(
            &storage,
            ChangeSet {
                edges: edges.clone(),
                ..make_changeset(scope.clone(), make_many_nodes(&artifact, NODES, 1))
            },
        )
        .await;
        let node_q = NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let edge_q = EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };

        let mut paged_nodes = Vec::new();
        let mut after = None;
        loop {
            let page = storage
                .nodes_page(node_q.clone(), chunk(5), after)
                .await
                .expect("node page");
            paged_nodes.extend(page.items);
            match page.next_cursor {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        let mut paged_edges = Vec::new();
        let mut after = None;
        loop {
            let page = storage
                .edges_page(edge_q.clone(), chunk(3), after)
                .await
                .expect("edge page");
            paged_edges.extend(page.items);
            match page.next_cursor {
                Some(next) => after = Some(next),
                None => break,
            }
        }
        assert_eq!(paged_nodes.len(), NODES, "the page walk reaches every node");
        assert_eq!(paged_edges.len(), edges.len(), "and every edge");

        for rows in [1, 4, 23] {
            let _ = take_issued_statements();
            let streamed = drain(storage.nodes_chunked(node_q.clone(), chunk(rows))).await;
            assert_eq!(
                take_issued_statements().len(),
                statements_for(NODES, rows),
                "chunk {rows}"
            );
            assert_eq!(streamed, paged_nodes, "nodes at chunk {rows}");

            let _ = take_issued_statements();
            let streamed = drain(storage.edges_chunked(edge_q.clone(), chunk(rows))).await;
            assert_eq!(
                take_issued_statements().len(),
                statements_for(edges.len(), rows),
                "chunk {rows}"
            );
            assert_eq!(streamed, paged_edges, "edges at chunk {rows}");
        }
    }

    /// A range read selects several windows of one identity, all sharing its
    /// id, so a chunk boundary inside that run must not drop the rest of it.
    /// One row per chunk puts a boundary between every window.
    ///
    /// The unscoped read runs over the same ids in two scopes. The schema keys
    /// a row by scope AND id, so nothing stops one id living in two scopes, and
    /// only the scope columns in the stream key keep the second from being
    /// skipped. The copy is raw SQL because `apply` derives the scope from the
    /// node and would never write that shape.
    #[tokio::test]
    async fn a_chunked_history_stream_yields_every_window_of_every_identity() {
        let storage = store().await;
        let first = artifact();
        let scope = Scope::Artifact(first.clone());
        for band in 1..=4 {
            let vs = Snapshot::committed(band).unwrap().value();
            apply(
                &storage,
                make_changeset(scope.clone(), make_many_nodes(&first, 3, vs)),
            )
            .await;
        }
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                     file_path, locator_json, snapshot_start, snapshot_end, enrichment_json,
                     enrichment_status, review_due, review_pass, content, veracity,
                     embedding_rejected, external_calls_json, split_label_json, structural_only)
                 SELECT scope_kind, artifact_id, 'mirror', node_id, kind, name,
                     file_path, locator_json, snapshot_start, snapshot_end, enrichment_json,
                     enrichment_status, review_due, review_pass, content, veracity,
                     embedding_rejected, external_calls_json, split_label_json, structural_only
                 FROM nodes",
                (),
            )
            .await
            .expect("mirror every row into a second scope");
        let history = |scope: Option<Scope>| NodeQuery {
            scope,
            snapshot: Some(SnapshotPredicate::AtOrAfter(
                Snapshot::committed(1).unwrap(),
            )),
            ..Default::default()
        };
        let windows = |nodes: Vec<Node>| {
            nodes
                .into_iter()
                .map(|n| {
                    (
                        n.core.id.as_str().to_owned(),
                        n.version.snapshot_start.value(),
                    )
                })
                .collect::<Vec<_>>()
        };

        let scoped = Some(Scope::Artifact(first.clone()));
        let whole =
            windows(drain(storage.nodes_chunked(history(scoped.clone()), chunk(10_000))).await);
        assert_eq!(whole.len(), 3 * 4, "one statement sees every window");
        let one_by_one = windows(drain(storage.nodes_chunked(history(scoped), chunk(1))).await);
        assert_eq!(one_by_one, whole, "scoped, one row per chunk");

        let whole = windows(drain(storage.nodes_chunked(history(None), chunk(10_000))).await);
        assert_eq!(whole.len(), 2 * 3 * 4, "both scopes, every window");
        let one_by_one = windows(drain(storage.nodes_chunked(history(None), chunk(1))).await);
        assert_eq!(one_by_one, whole, "unscoped, one row per chunk");
    }

    /// Walks every page of `q` at `limit` rows a page.
    async fn node_page_walk(storage: &SqliteStorage, q: &NodeQuery, limit: u32) -> Vec<Node> {
        let mut out = Vec::new();
        let mut after = None;
        loop {
            let page = storage
                .nodes_page(q.clone(), chunk(limit), after)
                .await
                .expect("node page");
            out.extend(page.items);
            match page.next_cursor {
                Some(next) => after = Some(next),
                None => return out,
            }
        }
    }

    /// Walks every page of `q` at `limit` rows a page.
    async fn edge_page_walk(storage: &SqliteStorage, q: &EdgeQuery, limit: u32) -> Vec<Edge> {
        let mut out = Vec::new();
        let mut after = None;
        loop {
            let page = storage
                .edges_page(q.clone(), chunk(limit), after)
                .await
                .expect("edge page");
            out.extend(page.items);
            match page.next_cursor {
                Some(next) => after = Some(next),
                None => return out,
            }
        }
    }

    /// Copies every row of `table` into the `mirror` branch of the same
    /// artifact, so one identity lives in two scopes. Raw SQL because `apply`
    /// derives the scope from the row and would never write that shape. Each
    /// copy is a version row of its own, so it takes a fresh uuid.
    async fn mirror_into_a_second_scope(storage: &SqliteStorage, table: &str) {
        let mut columns = column_list(storage, table).await;
        columns.retain(|c| c != "uuid");
        let source = columns
            .iter()
            .map(|c| {
                if c == "branch" {
                    "'mirror'".to_owned()
                } else {
                    c.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO {table} ({}) SELECT {source} FROM {table}",
                    columns.join(", ")
                ),
                (),
            )
            .await
            .expect("mirror every row into a second scope");
    }

    /// Four revisions of three nodes and two edges in one artifact, then the
    /// same rows again in a second scope: every identity has four windows in
    /// each of two scopes.
    async fn two_scope_history(storage: &SqliteStorage) {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        for band in 1..=4 {
            let vs = Snapshot::committed(band).unwrap().value();
            apply(
                storage,
                ChangeSet {
                    edges: vec![
                        edge_between(&artifact, "fn_0", "fn_1", vs),
                        edge_between(&artifact, "fn_1", "fn_2", vs),
                    ],
                    ..make_changeset(scope.clone(), make_many_nodes(&artifact, 3, vs))
                },
            )
            .await;
        }
        mirror_into_a_second_scope(storage, "nodes").await;
        mirror_into_a_second_scope(storage, "edges").await;
    }

    fn history_from_band_one() -> Option<SnapshotPredicate> {
        Some(SnapshotPredicate::AtOrAfter(
            Snapshot::committed(1).unwrap(),
        ))
    }

    fn edge_windows(edges: Vec<Edge>) -> Vec<(String, String, String, i64)> {
        edges
            .into_iter()
            .map(|e| {
                let Scope::Artifact(artifact) = &e.scope else {
                    panic!("an artifact edge: {e:?}");
                };
                (
                    artifact.branch.to_string(),
                    e.from.as_str().to_owned(),
                    e.to.as_str().to_owned(),
                    e.version.snapshot_start.value(),
                )
            })
            .collect()
    }

    /// The edge half of the history stream: a chunk boundary between two
    /// windows of one edge, or between one edge's two scopes, drops nothing.
    #[tokio::test]
    async fn a_chunked_history_edge_stream_yields_every_window_of_every_identity() {
        let storage = store().await;
        two_scope_history(&storage).await;
        let history = |scope: Option<Scope>| EdgeQuery {
            scope,
            snapshot: history_from_band_one(),
            ..Default::default()
        };
        let scoped = Some(Scope::Artifact(artifact()));
        let whole = edge_windows(
            drain(storage.edges_chunked(history(scoped.clone()), chunk(10_000))).await,
        );
        assert_eq!(whole.len(), 2 * 4, "one statement sees every window");
        let one_by_one =
            edge_windows(drain(storage.edges_chunked(history(scoped), chunk(1))).await);
        assert_eq!(one_by_one, whole, "scoped, one row per chunk");

        let whole = edge_windows(drain(storage.edges_chunked(history(None), chunk(10_000))).await);
        assert_eq!(whole.len(), 2 * 2 * 4, "both scopes, every window");
        let one_by_one = edge_windows(drain(storage.edges_chunked(history(None), chunk(1))).await);
        assert_eq!(one_by_one, whole, "unscoped, one row per chunk");
    }

    /// A page walk of a history read returns every window, scoped and not, at
    /// one row a page and at a size that splits a run of windows: the pages
    /// resume on every key the stream does, so they return what it returns.
    #[tokio::test]
    async fn a_history_page_walk_returns_every_window_of_every_identity() {
        let storage = store().await;
        two_scope_history(&storage).await;
        for scope in [Some(Scope::Artifact(artifact())), None] {
            let scopes = if scope.is_some() { 1 } else { 2 };
            let node_q = NodeQuery {
                scope: scope.clone(),
                snapshot: history_from_band_one(),
                ..Default::default()
            };
            let edge_q = EdgeQuery {
                scope: scope.clone(),
                snapshot: history_from_band_one(),
                ..Default::default()
            };
            let streamed_nodes = drain(storage.nodes_chunked(node_q.clone(), chunk(10_000))).await;
            let streamed_edges = drain(storage.edges_chunked(edge_q.clone(), chunk(10_000))).await;
            assert_eq!(streamed_nodes.len(), scopes * 3 * 4, "{scope:?}");
            assert_eq!(streamed_edges.len(), scopes * 2 * 4, "{scope:?}");
            for limit in [1, 3] {
                assert_eq!(
                    node_page_walk(&storage, &node_q, limit).await,
                    streamed_nodes,
                    "nodes, {scope:?}, {limit} a page"
                );
                assert_eq!(
                    edge_page_walk(&storage, &edge_q, limit).await,
                    streamed_edges,
                    "edges, {scope:?}, {limit} a page"
                );
            }
        }
    }

    /// A HEAD page's cursor names fewer keys than a history read orders by, so
    /// handing it to one is refused rather than resumed from a position it
    /// does not state.
    #[tokio::test]
    async fn a_cursor_from_a_differently_keyed_read_is_refused() {
        let storage = store().await;
        two_scope_history(&storage).await;
        let scope = Some(Scope::Artifact(artifact()));
        let head = NodeQuery {
            scope: scope.clone(),
            ..Default::default()
        };
        let cursor = storage
            .nodes_page(head, chunk(1), None)
            .await
            .expect("head page")
            .next_cursor
            .expect("more than one node");
        for q in [
            NodeQuery {
                scope: scope.clone(),
                snapshot: history_from_band_one(),
                ..Default::default()
            },
            NodeQuery::default(),
        ] {
            let refused = storage.nodes_page(q, chunk(1), Some(cursor.clone())).await;
            assert!(
                matches!(refused, Err(SqliteError::CorruptRow(_))),
                "{refused:?}"
            );
        }
        let refused = storage
            .edges_page(
                EdgeQuery {
                    scope,
                    ..Default::default()
                },
                chunk(1),
                Some(cursor),
            )
            .await;
        assert!(
            matches!(refused, Err(SqliteError::CorruptRow(_))),
            "a node cursor on an edge read: {refused:?}"
        );
    }

    /// A chunked drain re-issues its statement once per chunk, so each chunk
    /// must SEEK to its resume key in index order: a chunk that scanned and
    /// sorted the table would make a drain quadratic — measured before the
    /// unscoped keys took the primary key's order: 50k rows drained in 1.5 s,
    /// 200k in 29 s. Every read shape, scoped or not, HEAD or history, nodes
    /// or edges, is held to it; pages issue the same statement.
    #[tokio::test]
    async fn every_stream_chunk_seeks_its_index_without_sorting() {
        let storage = store().await;
        let mut reads = Vec::new();
        for scope in [Some(Scope::Artifact(artifact())), None] {
            let label = if scope.is_some() {
                "scoped"
            } else {
                "unscoped"
            };
            for (window, snapshot) in [("head", None), ("history", history_from_band_one())] {
                let node_q = NodeQuery {
                    scope: scope.clone(),
                    snapshot,
                    ..Default::default()
                };
                let edge_q = EdgeQuery {
                    scope: scope.clone(),
                    snapshot,
                    ..Default::default()
                };
                reads.push((
                    format!("{label} nodes {window}"),
                    "SEARCH nodes ",
                    node_keyset_read(Layout::NullOpen, &node_q, NODE_COLUMNS),
                ));
                reads.push((
                    format!("{label} edges {window}"),
                    "SEARCH edges ",
                    edge_keyset_read(Layout::NullOpen, &edge_q),
                ));
            }
        }
        assert_eq!(reads.len(), 8);
        for (name, outer_search, read) in reads {
            let after: Vec<Value> = read
                .keys
                .iter()
                .map(|key| {
                    if *key == "snapshot_start" {
                        Value::Integer(1)
                    } else {
                        Value::Text("k".into())
                    }
                })
                .collect();
            let (sql, params) = read.chunk_sql(Some(&after), 8).expect("chunk SQL");
            let mut rows = storage
                .conn
                .query(
                    &format!("EXPLAIN QUERY PLAN {sql}"),
                    rusqlite::params_from_iter(params),
                )
                .await
                .expect("explain");
            let mut plan = Vec::new();
            while let Some(row) = rows.next().await.expect("plan row") {
                plan.push(row.get::<String>(3).expect("plan detail"));
            }
            assert!(
                plan.iter().all(|step| !step.contains("TEMP B-TREE")),
                "{name}: the chunk sorts instead of walking an index: {plan:?}"
            );
            assert!(
                plan.iter().any(|step| step.starts_with(outer_search)),
                "{name}: the chunk does not seek the outer table: {plan:?}"
            );
        }
    }

    /// A HEAD stream yields each identity once even when a revision commits
    /// between two of its chunks: the successor window shares the identity the
    /// stream already passed. A revision AHEAD of the stream is read at its
    /// new window, as any read after the commit would.
    #[tokio::test]
    async fn a_head_stream_yields_a_node_revised_between_chunks_once() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        apply(
            &storage,
            make_changeset(scope.clone(), make_many_nodes(&artifact, 3, 1)),
        )
        .await;
        let mut stream = storage.nodes_chunked(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            chunk(1),
        );
        let first = stream.next().await.expect("first row").expect("decode");
        assert_eq!(first.core.name, "fn_0");

        apply(
            &storage,
            make_changeset(
                scope,
                vec![
                    make_node(&artifact, "fn_0", 2),
                    make_node(&artifact, "fn_2", 2),
                ],
            ),
        )
        .await;
        let rest = drain(stream).await;
        let seen: Vec<(String, i64)> = std::iter::once(first)
            .chain(rest)
            .map(|n| (n.core.name.to_string(), n.version.snapshot_start.value()))
            .collect();
        assert_eq!(
            seen,
            vec![("fn_0".into(), 1), ("fn_1".into(), 1), ("fn_2".into(), 2)]
        );
    }

    /// Nodes and edges written straight into the tables, cloned from one real
    /// row each so every clone decodes: `count` of each, alternating between
    /// the `main` and `mirror` branches so an unscoped read spans two scopes.
    /// Each node has one edge to the next node in its own branch.
    async fn corpus_of(storage: &SqliteStorage, count: i64) {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        apply(
            storage,
            ChangeSet {
                edges: vec![edge_between(&artifact, "fn_0", "fn_1", 1)],
                ..make_changeset(scope, make_many_nodes(&artifact, 2, 1))
            },
        )
        .await;
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TABLE n(i INTEGER PRIMARY KEY);
                 WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM c WHERE i < {last})
                 INSERT INTO n SELECT i FROM c;
                 CREATE TEMP TABLE seed_node AS SELECT * FROM nodes WHERE node_id LIKE '%/fn_0';
                 CREATE TEMP TABLE seed_edge AS SELECT * FROM edges;
                 DELETE FROM nodes; DELETE FROM edges;
                 UPDATE seed_node SET node_id = replace(node_id, '/fn_0', '/g_');
                 UPDATE seed_edge SET from_id = replace(from_id, '/fn_0', '/g_');",
                last = count - 1
            ))
            .await
            .expect("scratch tables");
        let node_columns = column_list(storage, "nodes").await;
        let mut edge_columns = column_list(storage, "edges").await;
        edge_columns.retain(|c| c != "uuid");
        let pick = |columns: &[String], renamed: &[(&str, &str)]| {
            columns
                .iter()
                .map(|c| {
                    renamed
                        .iter()
                        .find(|(name, _)| name == c)
                        .map_or_else(|| c.clone(), |(_, expr)| (*expr).to_owned())
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let branch = "CASE WHEN n.i % 2 = 0 THEN 'main' ELSE 'mirror' END";
        let clone_id = |column: &str, i: &str| {
            format!(
                "(CASE WHEN n.i % 2 = 0 THEN {column} \
                  ELSE replace({column}, '@main/', '@mirror/') END) || printf('%06d', {i})"
            )
        };
        let node_id = clone_id("node_id", "n.i");
        let from_row = fixture_node_uuid("n.i");
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO nodes ({}) SELECT {} FROM temp.seed_node, temp.n",
                    node_columns.join(", "),
                    pick(
                        &node_columns,
                        &[
                            ("branch", branch),
                            ("node_id", &node_id),
                            ("uuid", &from_row)
                        ]
                    )
                ),
                (),
            )
            .await
            .expect("clone nodes");
        let target = format!("CASE WHEN n.i + 2 < {count} THEN n.i + 2 ELSE n.i % 2 END");
        let from_id = clone_id("from_id", "n.i");
        let to_id = clone_id("from_id", &target);
        let to_row = fixture_node_uuid(&target);
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO edges ({}) SELECT {} FROM temp.seed_edge, temp.n",
                    edge_columns.join(", "),
                    pick(
                        &edge_columns,
                        &[
                            ("branch", branch),
                            ("from_id", &from_id),
                            ("to_id", &to_id),
                            ("from_row", &from_row),
                            ("to_row", &to_row)
                        ]
                    )
                ),
                (),
            )
            .await
            .expect("clone edges");
        storage
            .conn
            .execute_batch("ANALYZE")
            .await
            .expect("analyze");
    }

    /// A stable fixture UUID for node `i`, shared by the node and its incident edges.
    fn fixture_node_uuid(i: &str) -> String {
        format!("printf('00000000-0000-4000-8000-%012x', {i})")
    }

    async fn column_list(storage: &SqliteStorage, table: &str) -> Vec<String> {
        let mut rows = storage
            .conn
            .query(
                &format!("SELECT name FROM pragma_table_info('{table}')"),
                (),
            )
            .await
            .expect("columns");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("column") {
            out.push(row.get::<String>(0).expect("name"));
        }
        out
    }

    /// The measurement behind the unscoped stream's key order: drains an
    /// unscoped HEAD read of nodes and of edges over a generated corpus and
    /// prints rows, statements and wall time. Ignored because it measures; the
    /// plan test is the guard.
    #[tokio::test]
    #[ignore = "measurement: run with --run-ignored only"]
    async fn measure_unscoped_stream_cost_at_corpus_scale() {
        let rows: i64 = std::env::var("HYLLA_MEASURE_ROWS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(50_000);
        let storage = store().await;
        corpus_of(&storage, rows).await;
        let _ = take_issued_statements();
        let started = std::time::Instant::now();
        let nodes = drain(storage.nodes(NodeQuery::default())).await.len();
        let node_time = started.elapsed();
        let node_statements = take_issued_statements().len();
        let started = std::time::Instant::now();
        let edges = drain(storage.edges(EdgeQuery::default())).await.len();
        let edge_time = started.elapsed();
        let edge_statements = take_issued_statements().len();
        println!(
            "MEASURED rows={rows} nodes={nodes} statements={node_statements} time={node_time:?} \
             | edges={edges} statements={edge_statements} time={edge_time:?}"
        );
        assert_eq!(nodes as i64, rows);
        assert_eq!(edges as i64, rows);
    }

    /// The cost of drawing a large scope, printed: a file store of 100,000
    /// nodes with bodies of about 1 KB and 300,000 edges, drained through the
    /// graph reads at several chunk sizes, with the full reads at the shipped
    /// chunk beside them and the query plan of each graph chunk statement. It
    /// measures, so it runs only when `HYLLA_GRAPH_READ_BENCH` is set; the plan
    /// test above is the guard.
    #[tokio::test]
    async fn measure_graph_read_cost_of_a_large_view() {
        const NODES: i64 = 100_000;
        const EDGES_PER_NODE: i64 = 3;
        const REPEATS: usize = 3;
        if std::env::var_os("HYLLA_GRAPH_READ_BENCH").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("scratch folder");
        let storage = SqliteStorage::open_local(dir.path().join("bench.db"))
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let filled = std::time::Instant::now();
        large_view_of(&storage, NODES, NODES * EDGES_PER_NODE, true).await;
        println!("GRAPH_READ_BENCH fill={:?}", filled.elapsed());
        let scope = Scope::Artifact(artifact());
        let node_q = NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        let edge_q = EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        };

        for (name, read) in [
            (
                "graph nodes",
                node_keyset_read(Layout::NullOpen, &node_q, GRAPH_NODE_COLUMNS),
            ),
            (
                "graph edges",
                graph_edge_keyset_read(Layout::NullOpen, &edge_q),
            ),
        ] {
            let after: Vec<Value> = read
                .keys
                .iter()
                .map(|key| {
                    if *key == "snapshot_start" {
                        Value::Integer(1)
                    } else {
                        Value::Text("k".into())
                    }
                })
                .collect();
            for (chunk, (sql, params)) in [
                ("first", read.chunk_sql(None, 256).expect("first chunk SQL")),
                (
                    "resumed",
                    read.chunk_sql(Some(&after), 256).expect("chunk SQL"),
                ),
            ] {
                let mut rows = storage
                    .conn
                    .query(
                        &format!("EXPLAIN QUERY PLAN {sql}"),
                        rusqlite::params_from_iter(params),
                    )
                    .await
                    .expect("explain");
                let mut plan = Vec::new();
                while let Some(row) = rows.next().await.expect("plan row") {
                    plan.push(row.get::<String>(3).expect("plan detail"));
                }
                println!("GRAPH_READ_BENCH plan {name} {chunk}: {plan:?}");
            }
        }

        let best = |times: &mut Vec<std::time::Duration>| {
            times.sort();
            times[0]
        };
        for rows in [256, 2_048, 8_192] {
            let mut node_times = Vec::new();
            let mut edge_times = Vec::new();
            let (mut nodes, mut edges, mut node_statements, mut edge_statements) = (0, 0, 0, 0);
            for _ in 0..REPEATS {
                let _ = take_issued_statements();
                let started = std::time::Instant::now();
                nodes = drain(storage.graph_nodes_chunked(node_q.clone(), chunk(rows)))
                    .await
                    .len();
                node_times.push(started.elapsed());
                node_statements = take_issued_statements().len();
                let started = std::time::Instant::now();
                edges = drain(storage.graph_edges_chunked(edge_q.clone(), chunk(rows)))
                    .await
                    .len();
                edge_times.push(started.elapsed());
                edge_statements = take_issued_statements().len();
            }
            assert_eq!(nodes as i64, NODES);
            assert_eq!(edges as i64, NODES * EDGES_PER_NODE);
            println!(
                "GRAPH_READ_BENCH graph chunk={rows} nodes={nodes} node_statements={node_statements} \
                 node_time={:?} edges={edges} edge_statements={edge_statements} edge_time={:?}",
                best(&mut node_times),
                best(&mut edge_times)
            );
        }
        let mut node_times = Vec::new();
        let mut edge_times = Vec::new();
        for _ in 0..REPEATS {
            let started = std::time::Instant::now();
            let nodes = drain(storage.nodes(node_q.clone())).await.len();
            node_times.push(started.elapsed());
            let started = std::time::Instant::now();
            let edges = drain(storage.edges(edge_q.clone())).await.len();
            edge_times.push(started.elapsed());
            assert_eq!(
                (nodes as i64, edges as i64),
                (NODES, NODES * EDGES_PER_NODE)
            );
        }
        println!(
            "GRAPH_READ_BENCH full chunk=256 node_time={:?} edge_time={:?}",
            best(&mut node_times),
            best(&mut edge_times)
        );
    }

    /// Compare uncached scoped HEAD polls on the same graph as its closed history grows.
    #[tokio::test]
    #[ignore = "local measurement on a temporary million-node corpus"]
    async fn measure_corpus_head_count_max_3a() {
        large_head_fixture(true).await;
    }

    #[tokio::test]
    #[ignore = "large generated corpus migration; run explicitly with graph_head_million_closed"]
    async fn graph_head_million_closed() {
        large_head_fixture(false).await;
    }

    async fn large_head_fixture(compare_plans: bool) {
        const NODES: i64 = 1_000_000;
        const EDGES: i64 = 1_270_000;
        let dir = tempfile::tempdir().expect("scratch folder");
        let storage = SqliteStorage::open_local_as(dir.path().join("bench.db"), StoreRole::Corpus)
            .await
            .expect("open corpus fixture");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch("PRAGMA temp_store=FILE; PRAGMA temp.cache_size=-8192;")
            .await
            .expect("bounded fixture scratch");
        large_view_of(&storage, NODES, EDGES, false).await;
        // Each block of 1000 has ten adjacent superseded originals. Count the
        // union independently from the SQL, including the ring's wraparound.
        let closed_end = |i: i64| i % 1000 < 10;
        let hidden = (0..EDGES)
            .filter(|&j| closed_end(j % NODES) || closed_end((j % NODES + 1 + j / NODES) % NODES))
            .count() as u64;
        assert_eq!(hidden, 14_240); // 11,000 next-neighbour edges and 3,240 second neighbours.
        let columns = column_list(&storage, "nodes").await;
        let columns = columns
            .into_iter()
            .filter(|c| c != "uuid")
            .collect::<Vec<_>>();
        let copy_versions = |start: i64, end: &str, predicate: &str| {
            let values = columns
                .iter()
                .map(|c| match c.as_str() {
                    "snapshot_start" => start.to_string(),
                    "snapshot_end" => end.to_string(),
                    "node_id" => "node_id || printf('%06d', n.i)".into(),
                    _ => c.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "INSERT INTO nodes ({}) SELECT {values} FROM temp.seed_node, temp.n WHERE {predicate}",
                columns.join(", ")
            )
        };
        storage
            .conn
            .execute_batch(&format!(
                "BEGIN; UPDATE nodes SET snapshot_end=3 WHERE uuid IN
             (SELECT uuid FROM temp.n WHERE i % 1000 < 10); {}; COMMIT;",
                copy_versions(3, "NULL", "n.i % 1000 < 10")
            ))
            .await
            .expect("supersede incident nodes without rebinding edges");

        storage.conn.with_conn(|conn| {
            assert_eq!(conn.execute(
                "UPDATE edges SET snapshot_start=2 WHERE from_row=(SELECT uuid FROM temp.n WHERE i=0)
                 AND to_row=(SELECT uuid FROM temp.n WHERE i=1)", [],
            )?, 1);
            Ok(())
        }).await.expect("mark hidden edge for raw maximum");
        let mut history = 0;
        for closed in [31_000, 1_000_000] {
            // The remaining closed versions have no incident edges. Limit each
            // write journal to a batch, not a second million-row transaction.
            while history < closed - 10_000 {
                let next = (history + 10_000).min(closed - 10_000);
                storage
                    .conn
                    .execute_batch(&copy_versions(
                        0,
                        "1",
                        &format!("n.i >= {history} AND n.i < {next}"),
                    ))
                    .await
                    .expect("seed unreferenced closed history");
                history = next;
            }
            storage
                .conn
                .execute_batch("ANALYZE")
                .await
                .expect("fixture statistics");
            if !compare_plans && closed == 1_000_000 {
                storage
                    .conn
                    .execute_batch("DROP TABLE corpus_head_counts")
                    .await
                    .unwrap();
                storage.ensure_schema().await.unwrap();
                storage.check_corpus_head_counts().await.unwrap();
            }
            let reader = SqliteStorage::open_local_waiting(dir.path().join("bench.db")).await;
            reader
                .conn
                .with_read(move |conn| {
                    let actual: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM nodes WHERE snapshot_end IS NOT NULL",
                        [],
                        |r| r.get(0),
                    )?;
                    assert_eq!(actual, closed);
                    let unbound: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM edges WHERE from_row IS NULL OR to_row IS NULL",
                        [],
                        |r| r.get(0),
                    )?;
                    assert_eq!(unbound, 0);
                    Ok(())
                })
                .await
                .expect("validate fixture");
            let expected = (NODES as u64, EDGES as u64 - hidden, 3);
            let scope = Scope::Artifact(artifact());
            if !compare_plans {
                for requested in [None, Some(scope)] {
                    let before = reader.reader_vm_step_count();
                    let head = reader.graph_head(requested).await.unwrap();
                    let steps = reader.reader_vm_step_count() - before;
                    assert_eq!(
                        (head.node_count, head.edge_count, head.max_snapshot),
                        expected
                    );
                    eprintln!("HEAD history={closed} uncached steps={steps}");
                    assert!((1..500).contains(&steps));
                }
                continue;
            }
            for poll in 0..7 {
                let before = reader.reader_vm_step_count();
                let start = std::time::Instant::now();
                let head = hylla_storage::Storage::graph_head(&reader, Some(scope.clone()))
                    .await
                    .expect("public poll");
                let elapsed = start.elapsed();
                let steps = reader.reader_vm_step_count() - before;
                assert_eq!(
                    (head.node_count, head.edge_count, head.max_snapshot),
                    expected
                );
                assert_eq!(steps > 0, poll == 0);
                println!(
                    "HEAD_CACHE_BENCH closed={closed} hidden={hidden} poll={poll} ms={:.3} aggregate_steps={steps}",
                    elapsed.as_secs_f64() * 1000.0
                );
            }
            measure_head_aggregates(&reader, scope, closed, NODES as u64, EDGES as u64, hidden)
                .await;
            measure_guard_reads(&storage, closed).await;
        }
    }

    thread_local! {
        static HEAD_PLAN_SQL: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    }

    pub(super) fn capture_head_plan_sql(sql: &str) {
        HEAD_PLAN_SQL.with(|slot| {
            if let Some(save) = slot.borrow_mut().as_mut() {
                save.push(sql.to_owned());
            }
        });
    }

    fn benchmark_plan(
        conn: &Connection,
        sql: &str,
        params: &[Value],
    ) -> Result<Vec<(i64, i64, String)>, SqliteError> {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let plan = stmt
            .query_map(rusqlite::params_from_iter(params), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(plan)
    }

    async fn measure_head_aggregates(
        reader: &SqliteStorage,
        scope: Scope,
        closed: i64,
        nodes: u64,
        edges: u64,
        hidden: u64,
    ) {
        let read = EdgeRead::from(reader);
        assert!(read.role == StoreRole::Corpus);
        for (label, scope) in [
            ("scoped", Some(scope)),
            ("unscoped", None),
            ("empty", Some(Scope::Corpus)),
        ] {
            reader.conn.with_read(move |conn| {
                let params: Vec<Value> = scope.as_ref().map(scope_columns).into_iter()
                    .flat_map(|(kind, id, branch)| [kind, id, branch])
                    .map(|s| Value::Text(s.to_owned())).collect();
                let scope_filter = |prefix: &str| if scope.is_some() {
                    format!(" AND {prefix}scope_kind=?1 AND {prefix}artifact_id=?2 AND {prefix}branch=?3")
                } else { String::new() };
                let open = crate::window::open(read.layout, "edges.");
                let node_open = crate::window::open(read.layout, "n.");
                let mut checks = vec![];
                let mut endpoint_params = vec![];
                crate::window::push_edge_endpoint_visibility(read.layout, &mut checks, &mut endpoint_params, None);
                assert!(endpoint_params.is_empty());
                let endpoints = checks.join(" AND ");
                let edge_scope = scope_filter("edges.");
                // FILTER restricts the count, never the maximum. A NULL binding is not a missing UUID.
                let aggregate = |check: &str, source: &str| format!(
                    "SELECT COUNT(*) FILTER (WHERE {check}), COALESCE(MAX(edges.snapshot_start),0) \
                     FROM {source} WHERE {open}{edge_scope}"
                );
                let forward = aggregate(&endpoints, "edges");
                let open_edges = "edges INDEXED BY idx_edges_open_by_to";
                let indexed = aggregate(&endpoints, open_edges);
                let node_scope = scope_filter("n.");
                let set = format!(
                    "WITH live(uuid) AS MATERIALIZED (SELECT n.uuid FROM nodes n INDEXED BY idx_nodes_open \
                     WHERE {node_open}{node_scope}) {}",
                    aggregate("(edges.from_row IS NULL OR edges.from_row IN live) AND \
                               (edges.to_row IS NULL OR edges.to_row IN live)", open_edges)
                );
                let empty = label == "empty";
                let want_nodes = if empty { (0, 0) } else { (nodes, 3) };
                let want_raw = if empty { (0, 0) } else { (edges, 2) };
                let want_visible = if empty { (0, 0) } else { (edges-hidden, 2) };
                HEAD_PLAN_SQL.with(|slot| *slot.borrow_mut() = Some(vec![]));
                let capture = (|| -> Result<_, SqliteError> {
                    let n = head_count_max(conn, read, "nodes", scope.as_ref(), None)?;
                    let raw = head_count_max(conn, EdgeRead::work(read.layout), "edges", scope.as_ref(), None)?;
                    let visible = head_count_max(conn, read, "edges", scope.as_ref(), None)?;
                    Ok((n,raw,visible))
                })();
                let sql = HEAD_PLAN_SQL.with(|slot| slot.borrow_mut().take().unwrap());
                assert_eq!(capture?, (want_nodes, want_raw, want_visible));
                let [node_sql, plain, reverse]: [String; 3] = sql.try_into().expect("three production aggregates");
                let variants = [("plain", &plain), ("reverse", &reverse), ("forward", &forward),
                                ("forward-open-index", &indexed), ("open-uuid-set", &set)];
                for (variant, sql) in std::iter::once(("nodes", &node_sql)).chain(variants) {
                    let plan = benchmark_plan(conn, sql, &params)?;
                    println!("HEAD_PLAN closed={closed} scope={label} variant={variant} sql={sql:?} plan={plan:?}");
                }
                let measure = |sql: &str| -> Result<_, SqliteError> {
                    let mut stmt = conn.prepare(sql)?;
                    let (count,max): (i64,i64) = stmt.query_row(rusqlite::params_from_iter(params.iter()),
                        |row| Ok((row.get(0)?,row.get(1)?)))?;
                    Ok(((row_count(count)?,max), i64::from(stmt.get_status(rusqlite::StatementStatus::VmStep))))
                };
                for round in 0..if empty { 1 } else { 3 } {
                    for i in 0..variants.len() {
                        let (variant, sql) = variants[(i + round * 2) % variants.len()];
                        let start = std::time::Instant::now();
                        let (n, ns) = measure(&node_sql)?;
                        let (e, es) = measure(sql)?;
                        let ms = start.elapsed().as_secs_f64()*1000.0;
                        assert_eq!(n,want_nodes);
                        assert_eq!(e,if variant == "plain" {want_raw} else {want_visible});
                        assert!(ns > 0 && es > 0);
                        let total = ns + es;
                        println!("HEAD_VM closed={closed} scope={label} variant={variant} round={round} node_steps={ns} edge_steps={es} aggregate_steps={total} nodes={n:?} edges={e:?}");
                        println!("HEAD_TIME closed={closed} scope={label} variant={variant} round={round} aggregate_ms={ms:.3}");
                    }
                }
                Ok(())
            }).await.expect("measure uncached HEAD aggregates");
        }
    }

    #[tokio::test]
    async fn corpus_guards_skip_same_key_history() {
        let storage = store().await;
        let [retire, aliases, _, children] =
            crate::apply::corpus_guard_benchmark_sql(storage.layout());
        storage.conn.with_conn(move |conn| {
            let mut costs = Vec::new();
            for (first, last) in [(1, 16), (17, 4096)] {
                for (scope, artifact, branch, family, relation) in [
                    ("artifact", "repo", "main", "depends_on", "expresses"),
                    ("corpus", "", "", "depends_on", "alias-of"),
                    ("artifact", "repo", "main", "contains", ""),
                ] {
                    conn.execute("WITH RECURSIVE seq(n) AS (VALUES(?1) UNION ALL SELECT n+1 FROM seq WHERE n < ?2)
                        INSERT INTO edges(scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                            relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start, snapshot_end)
                        SELECT ?3, ?4, ?5, 'source', 'target', ?6, ?7, 'test', 1, 'extracted', n, n+1 FROM seq",
                        rusqlite::params![first,last,scope,artifact,branch,family,relation])?;
                }
                conn.execute_batch("ANALYZE edges")?;
                let mut stage = Vec::new();
                for (name, query, keys) in [
                    ("retirement", retire, vec!["target"]),
                    ("aliases", aliases, vec!["target"]),
                    ("children", children, vec!["artifact", "repo", "main", "source"]),
                ] {
                    let params = keys.into_iter().map(|k| Value::Text(k.into())).collect::<Vec<_>>();
                    let plan = benchmark_plan(conn, query, &params)?;
                    let mut stmt = conn.prepare(query)?;
                    assert!(stmt.query(rusqlite::params_from_iter(&params))?.next()?.is_none());
                    let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
                    eprintln!("{name} history={last} steps={steps} plan={plan:?}");
                    stage.push(steps);
                }
                costs.push(stage);
            }
            assert_eq!(costs[0], costs[1]);
            Ok(())
        }).await.unwrap();
    }

    /// The transaction keeps guard-specific edges out of the aggregate fixture.
    async fn measure_guard_reads(storage: &SqliteStorage, closed: i64) {
        let sql = crate::apply::corpus_guard_benchmark_sql(storage.layout());
        storage.conn.with_conn(move |conn| {
            let tx = conn.transaction()?;
            let scope = Scope::Artifact(artifact());
            let (kind, artifact, branch) = scope_columns(&scope);
            let namespace = hylla_model::corpus_concept_namespace();
            let concept = |name| NodeIdBuilder::new(&namespace).segment(name).build().to_string();
            let target = concept("guard-target");
            let alias = concept("guard-alias");
            for (id, kind, content) in [(&target, "concept.Concept", None), (&alias, "concept.ConceptAlias", Some(&target))] {
                tx.execute("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,name,kind,content,snapshot_start)
                            VALUES ('corpus','','',?1,?1,?2,?3,1)", rusqlite::params![id, kind, content])?;
            }
            let node = |i| -> Result<(String,String),rusqlite::Error> {
                tx.query_row("SELECT node_id, nodes.uuid FROM temp.n JOIN nodes ON nodes.uuid=n.uuid WHERE n.i=?", [i], |r| Ok((r.get(0)?,r.get(1)?)))
            };
            let (parent, parent_row) = node(20)?;
            let (child, child_row) = node(21)?;
            let (hidden, hidden_row) = node(0)?;
            let (miss, miss_row) = node(22)?;
            let alias_row: String = tx.query_row("SELECT uuid FROM nodes WHERE scope_kind='corpus' AND artifact_id='' AND branch='' AND node_id=?", [&alias], |r| r.get(0))?;
            let target_row: String = tx.query_row("SELECT uuid FROM nodes WHERE scope_kind='corpus' AND artifact_id='' AND branch='' AND node_id=?", [&target], |r| r.get(0))?;
            let insert = "INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,
                          snapshot_start,snapshot_end,from_row,to_row,algo_provenance,confidence,confidence_tier)
                          SELECT ?1,?2,?3,?4,?5,?6,?7,1,?8,?9,?10,algo_provenance,confidence,confidence_tier FROM temp.seed_edge";
            let alias_miss = concept("guard-closed-alias");
            let target_miss = concept("guard-closed-target");
            for (s,a,b,from,to,family,relation,end,fr,tr) in [
                (kind,artifact,branch,&parent,&target,"depends_on","expresses",None,Some(&parent_row),None),
                (kind,artifact,branch,&hidden,&target_miss,"depends_on","expresses",None,Some(&hidden_row),None),
                ("corpus","","",&alias,&target,"depends_on","alias-of",None,Some(&alias_row),Some(&target_row)),
                ("corpus","","",&alias_miss,&target_miss,"depends_on","alias-of",Some(2),None,None),
                (kind,artifact,branch,&parent,&child,"contains","",None,Some(&parent_row),Some(&child_row)),
                (kind,artifact,branch,&miss,&hidden,"contains","",None,Some(&miss_row),Some(&hidden_row)),
            ] {
                assert_eq!(tx.execute(insert, rusqlite::params![s,a,b,from,to,family,relation,end,fr,tr])?,1);
            }
            // Neither arm alone covers both retirement blockers: abandon can restore
            // a provisionally closed edge, and a working-only open edge blocks now.
            let provisional = concept("guard-provisional-close");
            let working_only = concept("guard-working-only");
            let working = Snapshot::working(1, 1).unwrap().value();
            for (id, end) in [(&provisional, Some(working)), (&working_only, None)] {
                assert_eq!(tx.execute(insert, rusqlite::params![kind,artifact,branch,parent,id,"depends_on","expresses",end,parent_row,None::<String>])?,1);
            }
            assert_eq!(tx.execute("UPDATE edges SET snapshot_start=? WHERE scope_kind=? AND artifact_id=? AND branch=? AND from_id=? AND to_id=?", rusqlite::params![working,kind,artifact,branch,parent,working_only])?,1);
            // These finally closed import versions are unrelated to all guard inputs.
            let closed_imports = if closed == 31_000 { 4_096 } else { 32_768 };
            assert_eq!(tx.execute("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,
                      snapshot_start,snapshot_end,from_row,to_row,algo_provenance,confidence,confidence_tier)
                      SELECT scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,0,1,from_row,to_row,
                      algo_provenance,confidence,confidence_tier FROM edges WHERE relation_kind='imports' LIMIT ?", [closed_imports as i64])?,closed_imports);
            println!("GUARD_FIXTURE closed_nodes={closed} unrelated_closed_imports={closed_imports} unrelated_open_imports=1270000");
            tx.execute_batch("ANALYZE edges")?;
            for ((guard, hit, absent, expected, version), sql) in [
                ("retirement", &target, &target_miss, &parent, None),
                ("alias-inventory", &target, &target_miss, &alias, None),
                ("stored-alias-projections", &alias, &alias_miss, &target, Some(1_i64)),
                ("containment", &parent, &miss, &child, Some(1)),
            ].into_iter().zip(sql) {
                let mut cases = vec![("hit",hit),("miss",absent)];
                if guard == "retirement" {
                    cases.extend([("published-only", &provisional), ("working-only", &working_only)]);
                }
                for (case, key) in cases {
                    let mut params = Vec::new();
                    if guard == "containment" {
                        params.extend([kind, artifact, branch].map(|s| Value::Text(s.to_owned())));
                    }
                    params.push(Value::Text(key.clone()));
                    let plan = benchmark_plan(&tx, sql, &params)?;
                    println!("GUARD_PLAN closed_nodes={closed} guard={guard} case={case} sql={sql:?} params={params:?} plan={plan:?}");
                    let mut stmt = tx.prepare(sql)?;
                    let start = std::time::Instant::now();
                    let mut rows = stmt.query(rusqlite::params_from_iter(&params))?;
                    let mut actual = Vec::new();
                    while let Some(row) = rows.next()? {
                        actual.push((row.get::<_,String>(0)?, if version.is_some() {Some(row.get::<_,i64>(1)?)} else {None}));
                        if guard == "retirement" { break; } // Its production lookup consumes at most one row.
                    }
                    drop(rows);
                    let ms = start.elapsed().as_secs_f64()*1000.0;
                    let steps = stmt.get_status(rusqlite::StatementStatus::VmStep);
                    assert_eq!(actual, if case == "miss" {vec![]} else {vec![(expected.clone(),version)]});
                    assert!(steps > 0);
                    println!("GUARD_VM closed_nodes={closed} guard={guard} case={case} vm_steps={steps} rows={actual:?}");
                    println!("GUARD_TIME closed_nodes={closed} guard={guard} case={case} query_ms={ms:.3}");
                }
            }
            tx.rollback()?;
            Ok(())
        }).await.expect("measure corpus guard queries");
    }

    /// One scope with edges to successive neighbours. Only the graph payload benchmark
    /// needs generated 1 KB bodies; the aggregate benchmark keeps seed-sized rows.
    async fn large_view_of(storage: &SqliteStorage, nodes: i64, edges: i64, large_bodies: bool) {
        let edges_per_node = (edges + nodes - 1) / nodes;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut seed = make_many_nodes(&artifact, 2, 1);
        seed[0].enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "a summary of about one line".to_string(),
        });
        apply(
            storage,
            ChangeSet {
                edges: vec![edge_between(&artifact, "fn_0", "fn_1", 1)],
                ..make_changeset(scope, seed)
            },
        )
        .await;
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TABLE n(i INTEGER PRIMARY KEY{uuid_column});
                 WITH RECURSIVE c(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM c WHERE i < {last})
                 INSERT INTO n(i) SELECT i FROM c;
                 CREATE TEMP TABLE k(j INTEGER PRIMARY KEY);
                 WITH RECURSIVE c(j) AS (SELECT 1 UNION ALL SELECT j + 1 FROM c WHERE j < {edges_per_node})
                 INSERT INTO k SELECT j FROM c;
                 CREATE TEMP TABLE seed_node AS SELECT * FROM nodes WHERE node_id LIKE '%/fn_0';
                 CREATE TEMP TABLE seed_edge AS SELECT * FROM edges;
                 DELETE FROM nodes; DELETE FROM edges;
                 UPDATE seed_node SET node_id = replace(node_id, '/fn_0', '/g_');
                 UPDATE seed_edge SET from_id = replace(from_id, '/fn_0', '/g_'),
                                      to_id = replace(to_id, '/fn_1', '/g_');",
                uuid_column = if large_bodies { "" } else { concat!(", uuid TEXT NOT NULL ", hylla_sqlite::uuid_v4_default!()) },
                last = nodes - 1
            ))
            .await
            .expect("scratch tables");
        let node_columns = column_list(storage, "nodes").await;
        let mut edge_columns = column_list(storage, "edges").await;
        edge_columns.retain(|c| c != "uuid");
        let pick = |columns: &[String], renamed: &[(&str, &str)]| {
            columns
                .iter()
                .map(|c| {
                    renamed
                        .iter()
                        .find(|(name, _)| name == c)
                        .map_or_else(|| c.clone(), |(_, expr)| (*expr).to_owned())
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let node_id = "node_id || printf('%06d', n.i)";
        let content = if large_bodies {
            "printf('fn g_%06d() { %s }', n.i, hex(randomblob(500)))"
        } else {
            "content"
        };
        let enrichment = "CASE WHEN n.i % 2 = 0 THEN enrichment_json END";
        let from_row = if large_bodies {
            fixture_node_uuid("n.i")
        } else {
            "n.uuid".into()
        };
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO nodes ({}) SELECT {} FROM temp.seed_node, temp.n",
                    node_columns.join(", "),
                    pick(
                        &node_columns,
                        &[
                            ("node_id", node_id),
                            ("content", content),
                            ("enrichment_json", enrichment),
                            ("uuid", &from_row)
                        ]
                    )
                ),
                (),
            )
            .await
            .expect("clone nodes");
        let from_id = "from_id || printf('%06d', n.i)";
        let target = format!("(n.i + k.j) % {nodes}");
        let to_id = format!("to_id || printf('%06d', {target})");
        let to_row = if large_bodies {
            fixture_node_uuid(&target)
        } else {
            format!("(SELECT dest.uuid FROM temp.n dest WHERE dest.i = {target})")
        };
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO edges ({}) SELECT {} FROM temp.seed_edge, temp.n, temp.k
                     WHERE n.i + (k.j - 1) * {nodes} < {edges}",
                    edge_columns.join(", "),
                    pick(
                        &edge_columns,
                        &[
                            ("from_id", from_id),
                            ("to_id", &to_id),
                            ("from_row", &from_row),
                            ("to_row", &to_row)
                        ]
                    )
                ),
                (),
            )
            .await
            .expect("clone edges");
        storage
            .conn
            .execute_batch("ANALYZE")
            .await
            .expect("analyze");
    }
}
