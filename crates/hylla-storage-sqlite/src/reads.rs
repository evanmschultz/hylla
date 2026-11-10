//! Cursor-drained + paged reads for the embedded SQLite adapter — the read
//! side matching [`hylla_storage::Storage`]'s `get_node`/`nodes`/
//! `nodes_page`/`edges`/`edges_page` shapes (see this crate's module doc for
//! why these stay inherent methods until every trait method exists).
//!
//! Two rules drive every query built here:
//!
//! - **Cursor-drained by default, explicit-limit truncation only**
//!   (SPEC §1.1.22 NO SILENT CAPS): [`SqliteStorage::nodes`]/[`SqliteStorage::edges`]
//!   stream every matching row with no page-size cap of their own — a
//!   caller draining the stream to completion sees everything. Only
//!   `nodes_page`/`edges_page` ever return fewer than all matching rows, and
//!   they always say so via [`hylla_model::Page::truncated`].
//! - **Real time-travel**: `snapshot = None` reads HEAD (`version_end IS
//!   NULL`); `Some(SnapshotPredicate::At(v))` selects whichever row's window
//!   actually contains `v` — including a closed history row `apply()` left
//!   behind when it closed a prior window (see `crate::apply`'s module doc) —
//!   and the four inequality comparators select COMMITTED history by
//!   `version_start`. Working-band GDD rows (the in-flight edit overlay) are
//!   excluded from every COMMITTED read: the four inequalities (F2) AND an
//!   `At(committed)` point-in-time read (DL-69 ruling 3 — the RETRO ghost).
//!   Only HEAD and a working-pinned `At(working)` read keep the overlay; see
//!   [`push_snapshot_predicate`].

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::stream::{BoxStream, try_unfold};
use hylla_model::{
    ArtifactRef, ConfidenceTier, ContainsSpan, Cursor, Edge, EdgeFamily, EdgeQuery, Enrichment,
    Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Page, Scope, Snapshot,
    SnapshotPredicate, SnapshotWindow, Validate,
};
use rusqlite::types::Value;
use rusqlite::{Connection, Row};

use hylla_storage::{GraphHead, WorkingBandState};

use crate::conn::Conn;
use crate::cursor::{ResumeKey, ResumeKind};
use crate::page::build_page;
use crate::schema::{WORK_CARD_PLACE, WORK_LIVE_END, WORK_QUESTION_IS_REQUEST};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// `kind`, `name` and `content` are cast to BLOB because each is raw text that
/// may legally contain U+0000 — a tier-2 node's `name` is its whole source
/// expression — and a BLOB is read by length. See
/// [`crate::text::blob_text`], the only thing permitted to read those positions.
const NODE_COLUMNS: &str = "scope_kind, artifact_id, branch, node_id, \
     CAST(kind AS BLOB) AS kind, CAST(name AS BLOB) AS name, \
     locator_json, version_start, version_end, enrichment_json, \
     CAST(CASE WHEN content_source_version IS NULL THEN content ELSE (SELECT source.content FROM nodes source WHERE source.scope_kind=nodes.scope_kind AND source.artifact_id=nodes.artifact_id AND source.branch=nodes.branch AND source.node_id=nodes.node_id AND source.version_start=nodes.content_source_version) END AS BLOB) AS content, veracity, embedding_rejected, external_calls_json, \
     split_label_json, structural_only, own_content_fingerprint";

/// How many columns [`NODE_COLUMNS`] selects, so a column a statement adds
/// after them is read at the right position.
const NODE_COLUMN_COUNT: usize = 17;

fn historical_enrichment_projection(projection: &str, _at: Option<Snapshot>) -> String {
    let table = if projection == NODE_COLUMNS {
        "nodes"
    } else if projection == EDGE_COLUMNS {
        "edges"
    } else {
        return projection.to_owned();
    };
    let pending = applied_candidate_exists_sql(table, "version_end");
    projection.replace(
        "version_start, version_end,",
        &format!(
            "version_start, CASE WHEN {pending} THEN NULL ELSE version_end END AS version_end,"
        ),
    )
}

/// An applied candidate is durable recovery state, not published corpus state.
fn applied_candidate_exists_sql(table: &str, endpoint: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM ingest_checkpoints pending \
         WHERE {table}.scope_kind = 'artifact' \
         AND pending.artifact_id = {table}.artifact_id \
         AND pending.branch = {table}.branch AND pending.state = 'applied' \
         AND pending.candidate_snapshot = {table}.{endpoint})"
    )
}

fn node_pairs_sql() -> String {
    format!(
        "SELECT {NODE_COLUMNS}, requested.key FROM json_each(?1) AS requested \
         CROSS JOIN nodes WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 \
         AND node_id = json_extract(requested.value, '$[0]') \
         AND version_start <= json_extract(requested.value, '$[1]') \
         AND CASE WHEN json_extract(requested.value, '$[1]') % ?5 = 0 THEN \
           (version_start < ?5 OR version_start % ?5 = 0) AND \
           (version_end IS NULL OR (version_end > json_extract(requested.value, '$[1]') AND version_end % ?5 = 0) \
            OR (version_end >= ?5 AND version_end % ?5 <> 0 AND NOT EXISTS \
              (SELECT 1 FROM nodes AS succ WHERE succ.scope_kind = nodes.scope_kind \
               AND succ.artifact_id = nodes.artifact_id AND succ.branch = nodes.branch \
               AND succ.node_id = nodes.node_id AND succ.version_start % ?5 = 0 \
               AND succ.version_start > nodes.version_start \
               AND succ.version_start <= json_extract(requested.value, '$[1]')))) \
         ELSE version_end IS NULL OR version_end > json_extract(requested.value, '$[1]') END"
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

const COMPACT_CARD_CONTENT: &str = "CASE WHEN NOT json_valid(nodes.content) THEN nodes.content WHEN EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation) THEN (SELECT validation_content FROM work_addressed_versions route WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.version_start=nodes.version_start) ELSE nodes.content END";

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
     relation_kind, algo_provenance, confidence, confidence_tier, version_start, version_end, \
     veracity, span_ordinal, span_start, span_end";

/// The one-node HEAD read [`SqliteStorage::get_node`] runs, named so a test
/// can measure the statement the read itself runs. Binds the scope triple and
/// the node id as `?1`..`?4`.
///
/// An applied but unfinalized ingest candidate is recovery state, not
/// published state: its new row stays hidden and the row it closed still
/// reads as HEAD. The open row seeks the partial open-window index; the
/// closed-by-candidate arm runs only while such a candidate exists, because
/// its checkpoint test is constant for the statement.
pub(crate) fn get_node_sql() -> String {
    let projection = historical_enrichment_projection(NODE_COLUMNS, None);
    let pending_start = applied_candidate_exists_sql("nodes", "version_start");
    let pending_close = applied_candidate_exists_sql("nodes", "version_end");
    format!(
        "SELECT {projection} FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND node_id = ?4 AND version_end IS NULL AND NOT {pending_start}
         UNION ALL
         SELECT {projection} FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND node_id = ?4
               AND EXISTS (SELECT 1 FROM ingest_checkpoints applied
                   WHERE ?1 = 'artifact' AND applied.artifact_id = ?2
                     AND applied.branch = ?3 AND applied.state = 'applied')
               AND version_end IS NOT NULL AND {pending_close} AND NOT {pending_start}"
    )
}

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
        self.head_node(scope, id, true).await
    }

    /// Keeps stored mutation identity separate from serving placement.
    ///
    /// # Errors
    /// Missing identity or a storage failure.
    pub async fn get_mutation_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, SqliteError> {
        self.head_node(scope, id, false).await
    }

    async fn head_node(
        &self,
        scope: &Scope,
        id: &NodeId,
        project: bool,
    ) -> Result<Node, SqliteError> {
        let sql = get_node_sql();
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
                        let node = row_to_node(row)?;
                        if project {
                            crate::projection::point_node_on(conn, node, None)
                        } else {
                            Ok(node)
                        }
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
    /// Scans EVERY row of the identity (no `version_end IS NULL` filter — the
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
                    "SELECT version_start, version_end FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4",
                )?;
                let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;

                let mut max: Option<i64> = None;
                while let Some(row) = rows.next()? {
                    let start: i64 = row.get(0)?;
                    let end: Option<i64> = row.get(1)?;
                    for v in [Some(start), end].into_iter().flatten() {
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
    /// (a mid-session delete CLOSES a row at a working `version_end`, consuming that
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
        self.conn
            .with_read(move |conn| Self::working_band_state_on(conn, &r))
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
        // a working `version_start` (an open working edit) OR a working
        // `version_end` (a mid-session delete/edge-remove CLOSE, whose
        // `version_start` stays COMMITTED — `% SCALE = 0` — and has NO successor
        // row). Counting only working starts would classify a delete-only /
        // edge-remove-only crashed session as FRESH (`row_count = 0` while
        // `max_working` is populated), silently continuing a dead session's band.
        // The `OR` dedupes per row (a row opened AND closed in-session counts once).
        let mut stmt = conn.prepare(
            "SELECT
                     (SELECT COUNT(*) FROM nodes
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((version_start >= ?1 AND version_start % ?1 != 0)
                              OR (version_end IS NOT NULL
                                   AND version_end >= ?1 AND version_end % ?1 != 0)))
                   + (SELECT COUNT(*) FROM edges
                       WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                         AND ((version_start >= ?1 AND version_start % ?1 != 0)
                              OR (version_end IS NOT NULL
                                   AND version_end >= ?1 AND version_end % ?1 != 0))) AS row_count,
                     (SELECT MAX(v) FROM (
                          SELECT version_start AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND version_start >= ?1 AND version_start % ?1 != 0
                          UNION ALL
                          SELECT version_end AS v FROM nodes
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND version_end IS NOT NULL
                             AND version_end >= ?1 AND version_end % ?1 != 0
                          UNION ALL
                          SELECT version_start AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND version_start >= ?1 AND version_start % ?1 != 0
                          UNION ALL
                          SELECT version_end AS v FROM edges
                           WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                             AND version_end IS NOT NULL
                             AND version_end >= ?1 AND version_end % ?1 != 0
                     )) AS max_working",
        )?;
        let mut rows = stmt.query((scale, scope_kind, artifact_id, branch))?;

        // The aggregate always yields exactly one row; a missing row is a
        // driver-level failure, surfaced loud rather than defaulted to `None`.
        let row = rows.next()?.ok_or_else(|| {
            SqliteError::CorruptRow("working_band_state aggregate returned no row".into())
        })?;
        let row_count: i64 = row.get(0)?;
        let max_working: Option<i64> = row.get(1)?;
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
            (n, Some(v)) => {
                let s = Snapshot::new(v);
                // COUNT(*) is always >= 0; cast to the u64 the report field carries.
                #[allow(clippy::cast_sign_loss)]
                let row_count = n as u64;
                Ok(Some(WorkingBandState {
                    band: s.band(),
                    max_seq: s.seq(),
                    row_count,
                }))
            }
        }
    }

    /// Backs [`hylla_storage::Storage::graph_head`]: the cheap O(1) live-head
    /// marker for `scope` — open (HEAD) node/edge counts + the greatest open
    /// `version_start`, via ONE `COUNT`/`MAX` aggregate per table, never a row
    /// drain (that would defeat a poll marker's whole point).
    ///
    /// `version_end IS NULL` restricts to the currently-open window — the SAME
    /// HEAD predicate `get_node`/`nodes(snapshot=None)` use — so a closed
    /// history row never inflates a count, and a re-ingest that closes then
    /// reopens windows advances `max_snapshot`. `max_snapshot` folds the max
    /// over BOTH tables so an edges-only write (a new relationship between
    /// existing nodes) still moves the marker. Empty scope → all-zero
    /// (`COALESCE(MAX, 0)`), never a `NULL`/error.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, SqliteError> {
        // One operation over both aggregates: a write committing between them
        // would pair one table's pre-write count with the other's post-write
        // count.
        self.conn
            .with_read(move |conn| {
                let (node_count, node_max) = head_count_max(conn, "nodes", scope.as_ref())?;
                let (edge_count, edge_max) = head_count_max(conn, "edges", scope.as_ref())?;
                Ok(GraphHead {
                    node_count,
                    edge_count,
                    max_snapshot: node_max.max(edge_max),
                })
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::high_water`]: one aggregate per table
    /// over every row in `scope`, closed ones included, since a close with no
    /// successor is exactly the snapshot an open-window marker cannot see.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a driver/transport failure.
    pub async fn high_water(&self, scope: &Scope) -> Result<Snapshot, SqliteError> {
        let scope = scope.clone();
        let counter = Arc::clone(&self.reader_high_water_queries);
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                scope_high_water(conn, scope_kind, artifact_id, branch, Some(&counter))
            })
            .await
    }
}

/// Runs the `SELECT COUNT(*), COALESCE(MAX(version_start), 0)` open-window
/// aggregate for one `table`, optionally scope-filtered. `table` is one of
/// two hardcoded call-site literals (`"nodes"`/`"edges"`) — never caller
/// input — so interpolating it is injection-safe; every VALUE is a bound
/// param, matching this module's zero-string-interpolation posture.
fn head_count_max(
    conn: &Connection,
    table: &str,
    scope: Option<&Scope>,
) -> Result<(u64, i64), SqliteError> {
    let mut clauses = vec!["version_end IS NULL".to_string()];
    let mut params: Vec<Value> = Vec::new();
    if let Some(scope) = scope {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        clauses.push("scope_kind = ?".to_string());
        params.push(Value::Text(scope_kind.to_string()));
        clauses.push("artifact_id = ?".to_string());
        params.push(Value::Text(artifact_id.to_string()));
        clauses.push("branch = ?".to_string());
        params.push(Value::Text(branch.to_string()));
    }
    let sql = format!(
        "SELECT COUNT(*), COALESCE(MAX(version_start), 0) FROM {table} WHERE {}",
        clauses.join(" AND ")
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    // A `COUNT`/`MAX` aggregate over any (even empty) table always yields
    // exactly one row — a missing row means a driver-level failure, surfaced
    // loud rather than defaulted to zero.
    let row = rows.next()?.ok_or_else(|| {
        SqliteError::CorruptRow(format!("aggregate over {table} returned no row"))
    })?;
    let count: i64 = row.get(0)?;
    // COUNT(*) is always >= 0; cast to the u64 the count field carries.
    #[allow(clippy::cast_sign_loss)]
    let count = count as u64;
    let max: i64 = row.get(1)?;
    Ok((count, max))
}

impl SqliteStorage {
    /// Streams unanswered settings request identities without their bodies.
    pub fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'static, Result<NodeId, SqliteError>> {
        Box::pin(row_stream(
            self.conn.clone(),
            Self::work_pending_request_read(
                scope,
                at,
                self.work_projection_schema
                    .load(std::sync::atomic::Ordering::Acquire),
            ),
            row_to_node_id,
            STREAM_CHUNK_ROWS,
        ))
    }

    /// The read walks settings requests alone, so it costs what they hold and no
    /// ordinary question, however many a board has answered. Both clauses are literal:
    /// a bound kind does not imply the partial index's predicate.
    fn work_pending_request_read(scope: Scope, at: Snapshot, metadata: bool) -> KeysetRead {
        let mut read = node_keyset_read(
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
            NODE_ID_COLUMN,
        );
        if metadata {
            read.table = "nodes INDEXED BY idx_work_requests";
        }
        read.clauses.push("kind = 'work.question'".into());
        read.clauses.push(WORK_QUESTION_IS_REQUEST.into());
        let (mut clauses, params) = edge_predicates(&EdgeQuery {
            scope: Some(scope),
            kinds: vec!["answers".into()],
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        });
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
        let mut read = Self::work_addressed_read(scope, at, recipients.clone());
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
        read.clauses.push(format!("CASE WHEN NOT json_valid(nodes.content) THEN 1 WHEN {ready} THEN EXISTS(SELECT 1 FROM work_addressed_routes route JOIN json_each(?) recipient ON recipient.value=route.recipient WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.version_start=nodes.version_start) ELSE {fallback} END"));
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

    fn work_addressed_read(scope: Scope, at: Snapshot, recipients: Vec<String>) -> KeysetRead {
        let mut read = node_keyset_read(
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
        let (sql, params) = Self::work_recipient_removals_query(scope, card, at);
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
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> (String, Vec<Value>) {
        let (nodes, mut params) = node_predicates(&NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        });
        let (edges, edge_params) = edge_predicates(&EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        });
        params.extend(edge_params);
        params.push(Value::Text(card.to_string()));
        let sql = format!(
            "WITH n AS (SELECT rowid AS stored_row, node_id, kind, version_start FROM nodes WHERE {}),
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
             ORDER BY n.version_start, n.node_id",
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
        self.work_card_rows_of(scope, cards, at, Self::work_card_facts_query_with_metadata)
            .await
    }

    /// Reads where the selected cards sit, with the facts read's own selection and its
    /// own checks on each card's row. Nothing of a card's thread is read, so what a
    /// thread holds neither costs this read nor fails it.
    ///
    /// # Errors
    /// Invalid stored fields of a selected card or storage failure.
    pub async fn work_card_places_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, SqliteError> {
        let rows = self
            .work_card_rows_of(scope, cards, at, Self::work_card_places_query_with_metadata)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| hylla_storage::WorkCardPlace {
                id: row.id,
                key: row.key,
                column: row.column,
                step_column: row.step_column,
                archived: row.archived,
            })
            .collect())
    }

    async fn work_card_rows_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
        query: CardRowsQuery,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, SqliteError> {
        use hylla_storage::WorkCardSelection;

        let metadata = self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        let scope = scope.clone();
        let cards = cards.clone();
        let diagnostics = Arc::clone(&self.read_diagnostics);
        let _phase = diagnostics.phase("compact_facts_adapter");
        self.conn
            .with_read(move |conn| {
                let mut facts = Vec::new();
                let ids_phase = diagnostics.phase("compact_facts_id_enumeration");
                let (driver, values): (CardFactsDriver, Vec<String>) = match &cards {
                    WorkCardSelection::Ids(ids) => (
                        CardFactsDriver::OneId,
                        ids.iter().map(ToString::to_string).collect(),
                    ),
                    WorkCardSelection::IdsStarting(start) => (
                        CardFactsDriver::OneId,
                        node_ids_starting(conn, &scope, start, &diagnostics)?,
                    ),
                    WorkCardSelection::Columns(columns) => {
                        (CardFactsDriver::OneColumn, columns.clone())
                    }
                };
                drop(ids_phase);
                if values.is_empty() {
                    return Ok(facts);
                }
                let _facts_phase = diagnostics.phase("compact_facts_statements");
                let (sql, params) = query(&scope, at, metadata, driver);
                let mut statement = conn.prepare(&sql)?;
                for value in values {
                    diagnostics.count(crate::read_diagnostics::ReadEvent::CardFactsStatement);
                    let before = facts.len();
                    push_card_facts(&mut statement, &params, driver, value, &mut facts)?;
                    if let Some(mut rows) =
                        diagnostics.counter(crate::read_diagnostics::ReadEvent::CardFactsRow)
                    {
                        for _ in before..facts.len() {
                            rows.count();
                        }
                    }
                }
                diagnostics.card_facts_steps(&statement);
                Ok(sorted_card_facts(facts))
            })
            .await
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
    fn work_card_facts_query_with_metadata(
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        driver: CardFactsDriver,
    ) -> (String, Vec<Value>) {
        Self::work_card_rows_query(scope, at, metadata, driver, CardThread::Read)
    }

    /// The facts statement with no walk of a thread. The row's shape stays the same, so
    /// one decoder holds both reads to one set of checks, and its two activity columns
    /// are NULL, so that its activity is the card's own and must go no further than here.
    fn work_card_places_query_with_metadata(
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        driver: CardFactsDriver,
    ) -> (String, Vec<Value>) {
        Self::work_card_rows_query(scope, at, metadata, driver, CardThread::Skip)
    }

    fn work_card_rows_query(
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
        driver: CardFactsDriver,
        thread: CardThread,
    ) -> (String, Vec<Value>) {
        let read_thread = matches!(thread, CardThread::Read);
        let (node_clauses, node_params) = node_predicates(&NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        });
        let (edge_clauses, edge_params) = edge_predicates(&EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        });
        let step_clauses = pinned_start_not_seekable(&edge_clauses);
        let live = Value::Integer(at.value());
        let mut params = Vec::new();
        // The seek on an index's end key sits behind each relation's own predicates.
        for _windows in 0..2 {
            params.extend(node_params.clone());
            params.push(live.clone());
        }
        if read_thread {
            params.extend(node_params);
            for _thread in 0..2 {
                params.extend(edge_params.clone());
                params.push(live.clone());
            }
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
        let (driven_by, windows_by) = if metadata {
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
        let (on_index, answers_index) = if metadata {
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
        let nodes = node_clauses.join(" AND ");
        let edges = edge_clauses.join(" AND ");
        let thread_relations = if read_thread {
            format!(
                "n AS NOT MATERIALIZED (SELECT node_id, version_start FROM nodes WHERE {nodes}),
             e AS NOT MATERIALIZED (SELECT from_id, to_id, relation_kind
                 FROM edges INDEXED BY {on_index} WHERE relation_kind = 'on' AND {edges} AND {WORK_LIVE_END} > ?),
             answer_edge AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {answers_index} WHERE relation_kind = 'answers' AND {edges} AND {WORK_LIVE_END} > ?),"
            )
        } else {
            String::new()
        };
        let (latest_on, latest_answer) = if read_thread {
            (
                format!(
                    "(SELECT MAX(CASE WHEN n.node_id IS NULL THEN {MISSING_THREAD_ENDPOINT} ELSE n.version_start END)
                     FROM e LEFT JOIN n ON n.node_id = e.from_id
                     WHERE e.to_id = picked.node_id AND e.relation_kind = 'on')"
                ),
                format!(
                    "(SELECT MAX(CASE WHEN n.node_id IS NULL THEN {MISSING_THREAD_ENDPOINT} ELSE n.version_start END)
                     FROM e on_edge CROSS JOIN answer_edge answer ON answer.to_id = on_edge.from_id
                     LEFT JOIN n ON n.node_id = answer.from_id
                     WHERE on_edge.to_id = picked.node_id AND on_edge.relation_kind = 'on')"
                ),
            )
        } else {
            ("NULL".to_owned(), "NULL".to_owned())
        };
        let sql = format!(
            "WITH picked AS NOT MATERIALIZED (SELECT rowid AS stored_row, node_id, version_start,
                     {WORK_CARD_PLACE} AS place
                 FROM nodes {driven_by} WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ?),
             window_of AS NOT MATERIALIZED (SELECT node_id
                 FROM nodes {windows_by} WHERE kind='work.card' AND {nodes} AND {WORK_LIVE_END} > ?),
             cards AS NOT MATERIALIZED (SELECT nodes.rowid AS stored_row, nodes.name, nodes.content AS raw,
                 CASE WHEN json_valid({COMPACT_CARD_CONTENT}) THEN {COMPACT_CARD_CONTENT} ELSE '{{}}' END AS content,
                 json_valid({COMPACT_CARD_CONTENT}) AS valid_content FROM nodes WHERE kind='work.card'),
             {thread_relations}
             step AS NOT MATERIALIZED (SELECT from_id FROM edges WHERE relation_kind = 'step_of' AND {steps})
             SELECT picked.node_id, CAST(card.name AS BLOB), CAST(json_extract(card.content, '$.column') AS BLOB),
                 CAST(CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM step WHERE step.from_id = picked.node_id)
                     THEN json_extract(card.content, '$.body') END AS BLOB),
                 json_type(card.content, '$.archived'), json_type(card.content, '$.pinned'),
                 picked.version_start,
                 (SELECT MIN(version_start) FROM nodes first
                     WHERE first.scope_kind = ? AND first.artifact_id = ? AND first.branch = ?
                     AND first.node_id = picked.node_id AND first.version_start <= ?
                     AND (first.version_start < ? OR first.version_start % ? = 0)),
                 {latest_on},
                 {latest_answer},
                 json_type(card.content, '$.column'),
                 CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM step WHERE step.from_id = picked.node_id)
                     THEN json_type(card.content, '$.body') END, card.valid_content,
                 CAST(picked.place AS BLOB),
                 CASE WHEN json_extract(card.content, '$.column') IS NULL THEN {raw_column} IS NOT NULL END,
                 CASE WHEN json_valid(card.raw) THEN json_type(card.raw, '$.pinned') END,
                 (SELECT count(*) FROM window_of WHERE window_of.node_id = picked.node_id)
             FROM picked JOIN cards card ON card.stored_row = picked.stored_row {selected}",
            steps = step_clauses.join(" AND "),
        );
        let sql = if metadata {
            sql
        } else {
            sql.replace(COMPACT_CARD_CONTENT, "nodes.content")
        };
        (sql, params)
    }

    /// Backs [`hylla_storage::Storage::work_cards_files_latest`]: for each card, in
    /// request order, the newest opening at `at` of a file edge into the card, into an
    /// item `on` it, or into an answer to such an item. One statement, run once per card
    /// on one read, so every card sees the same file state. Receipts are not read: a
    /// receipt never marks a card touched.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn work_cards_files_latest(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, Option<Snapshot>)>, SqliteError> {
        if cards.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        let (sql, params) = Self::work_cards_files_query(scope, at, metadata);
        let cards = cards.to_vec();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut latest = Vec::with_capacity(cards.len());
                for card in &cards {
                    let bound = params.iter().cloned().chain(std::iter::repeat_n(
                        Value::Text(card.to_string()),
                        FILES_CARD_BINDS,
                    ));
                    let newest = statement.query_row(rusqlite::params_from_iter(bound), |row| {
                        let mut newest: Option<i64> = None;
                        for column in 0..FILES_CARD_BINDS {
                            newest = newest.max(row.get::<_, Option<i64>>(column)?);
                        }
                        Ok(newest)
                    })?;
                    latest.push((card.clone(), newest.map(Snapshot::new)));
                }
                Ok(latest)
            })
            .await
    }

    /// One statement holding no materialized relation, no automatic index and no sort,
    /// for the reason [`Self::work_card_facts_query_with_metadata`] gives. Each relation
    /// is its own seek on its own index, so a card costs its own thread's shape and the
    /// files hung on it, and no other card's. A per-card scalar aggregate needs no
    /// GROUP BY, so SQLite builds no temp B-tree. The card id is bound last,
    /// [`FILES_CARD_BINDS`] times.
    fn work_cards_files_query(scope: &Scope, at: Snapshot, metadata: bool) -> (String, Vec<Value>) {
        let (edge_clauses, edge_params) = edge_predicates(&EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        });
        let live = Value::Integer(at.value());
        let mut params = Vec::new();
        for _relation in 0..3 {
            params.extend(edge_params.clone());
            params.push(live.clone());
        }
        // Without the work schema there is no partial index to name; the shared one
        // still seeks each edge by its target.
        let [on_index, answers_index, attached_index] = if metadata {
            [
                "idx_work_on_into",
                "idx_work_answers_into",
                "idx_work_attached_into",
            ]
        } else {
            ["idx_edges_into"; 3]
        };
        let sql = format!(
            "WITH e AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {on_index} WHERE relation_kind = 'on' AND {edges} AND {WORK_LIVE_END} > ?),
             answer_edge AS NOT MATERIALIZED (SELECT from_id, to_id
                 FROM edges INDEXED BY {answers_index} WHERE relation_kind = 'answers' AND {edges} AND {WORK_LIVE_END} > ?),
             attached AS NOT MATERIALIZED (SELECT to_id, version_start
                 FROM edges INDEXED BY {attached_index} WHERE relation_kind = 'attached_to' AND {edges} AND {WORK_LIVE_END} > ?)
             SELECT
                 (SELECT MAX(attached.version_start) FROM attached WHERE attached.to_id = ?),
                 (SELECT MAX(sat.version_start) FROM e CROSS JOIN attached sat ON sat.to_id = e.from_id
                     WHERE e.to_id = ?),
                 (SELECT MAX(sat.version_start) FROM e CROSS JOIN answer_edge answer ON answer.to_id = e.from_id
                     CROSS JOIN attached sat ON sat.to_id = answer.from_id WHERE e.to_id = ?)",
            edges = edge_clauses.join(" AND "),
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
        let query = NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        };
        let (mut clauses, mut params) = node_predicates(&query);
        clauses.push("node_id = ?".to_owned());
        params.push(Value::Text(id.to_string()));
        let sql = format!(
            "SELECT {} FROM nodes WHERE {}",
            historical_enrichment_projection(NODE_COLUMNS, Some(at)),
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
                crate::projection::point_node_on(conn, row_to_node(row)?, Some(at))
            })
            .await
    }

    /// Backs [`hylla_storage::Storage::first_opened_node_at`]. `idx_nodes_opened`
    /// yields the scope's rows in open order, so the read seeks to the scope and
    /// stops at the first committed row of `kind`, once the ties at its open
    /// snapshot are read. It passes only rows of other kinds opened before that
    /// one, a count fixed once that row exists, and never any node's later
    /// versions. The index is named because without it the planner may drive
    /// from a partial index over every version of `kind` and sort them.
    ///
    /// # Errors
    /// A malformed row or a storage failure.
    pub async fn first_opened_node_at(
        &self,
        scope: &Scope,
        kind: &str,
        at: Snapshot,
    ) -> Result<Option<Node>, SqliteError> {
        let sql = format!(
            "SELECT {NODE_COLUMNS} FROM nodes INDEXED BY idx_nodes_opened \
             WHERE scope_kind = ? AND artifact_id = ? AND branch = ? \
             AND version_start <= ? AND version_start % ? = 0 AND nodes.kind = ? \
             ORDER BY version_start, node_id LIMIT 1"
        );
        let scope = scope.clone();
        let kind = kind.to_owned();
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        self.conn
            .with_read(move |conn| {
                let (scope_kind, artifact, branch) = scope_columns(&scope);
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params![
                    scope_kind,
                    artifact,
                    branch,
                    at.value(),
                    Snapshot::SCALE,
                    kind
                ])?;
                let Some(row) = rows.next()? else {
                    return Ok(None);
                };
                count_payload(&payload_rows);
                row_to_node(row).map(Some)
            })
            .await
    }

    /// A JSON request table avoids SQL variable limits without dropping or chunking pairs.
    pub async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, SqliteError>>, SqliteError> {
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
                let mut statement = conn.prepare(&node_pairs_sql())?;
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
                    // `requested.key` follows the node columns.
                    let index = usize::try_from(row.get::<_, i64>(NODE_COLUMN_COUNT)?)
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
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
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
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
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
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let mut read = node_keyset_read(
            &NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
            "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, version_start, version_end, enrichment_json, CAST(CASE WHEN NOT json_valid(nodes.content) THEN nodes.content WHEN EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation) THEN (SELECT validation_content FROM work_addressed_versions route WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.version_start=nodes.version_start) WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only, own_content_fingerprint",
        );
        read.restrict_to_identities(ids);
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            read.projection = "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, version_start, version_end, enrichment_json, CAST(CASE WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only, own_content_fingerprint";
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
        let read = bulk_edge_keyset_read(scope, ids, incoming, kinds, at);
        let edge_rows = Arc::clone(&self.reader_edge_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&edge_rows);
                row_to_edge(row)
            },
            STREAM_CHUNK_ROWS,
        ))
    }

    /// Receipt payload validity belongs to the Work decoder, including foreign owners.
    pub fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        if ids.is_empty() {
            return Box::pin(futures::stream::empty());
        }
        let read = Self::work_receipt_edge_read(scope, ids, recipients, at);
        let edge_rows = Arc::clone(&self.reader_edge_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&edge_rows);
                row_to_edge(row)
            },
            STREAM_CHUNK_ROWS,
        ))
    }

    fn work_receipt_edge_read(
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> KeysetRead {
        let mut read = bulk_edge_keyset_read(scope, ids, true, &["receipt_of".into()], at);
        let (mut clauses, params) = node_predicates(&NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..Default::default()
        });
        clauses.push("nodes.node_id = edges.from_id".into());
        clauses.push("(CASE WHEN NOT json_valid(nodes.content) THEN 1 WHEN nodes.kind != 'work.receipt' THEN json_type(nodes.content, '$.receipt') IS NULL OR json_type(nodes.content, '$.receipt') = 'null' ELSE 0 END OR EXISTS (SELECT 1 FROM work_receipt_routes route JOIN json_each(?) recipient ON recipient.value = route.recipient WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.version_start=nodes.version_start))".into());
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

    /// [`SqliteStorage::nodes`] fetching `chunk_rows` rows per statement.
    pub(crate) fn nodes_chunked(
        &self,
        q: NodeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let read = node_keyset_read(&q, NODE_COLUMNS);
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
        let read = node_keyset_read(&q, NODE_ID_COLUMN);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node_id,
            STREAM_CHUNK_ROWS,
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
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            id_prefix_read(scope, prefix),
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
        let read = node_keyset_read(&q, NODE_COLUMNS);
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
        let read = edge_keyset_read(&q);
        let edge_rows = Arc::clone(&self.reader_edge_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&edge_rows);
                row_to_edge(row)
            },
            chunk_rows,
        ))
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
        let read = edge_keyset_read(&q);
        let edge_rows = Arc::clone(&self.reader_edge_rows);
        self.keyset_page(
            read,
            ResumeKind::Edge,
            move |row| {
                count_payload(&edge_rows);
                row_to_edge(row)
            },
            limit,
            after,
        )
        .await
    }
}

pub(crate) const HIGH_WATER_SQL: [&str; 2] = [
    "SELECT COALESCE(MAX(COALESCE(version_end, version_start)), 0) FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
    "SELECT COALESCE(MAX(COALESCE(version_end, version_start)), 0) FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
];

/// The greatest snapshot any node or edge row of one scope opened or closed
/// at, closed history included. Takes a connection so a write transaction
/// reads it under its own lock, where no other writer can move it.
///
/// # Errors
/// [`SqliteError::Backend`] on a driver/transport failure.
pub(crate) fn scope_high_water(
    conn: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    reader_queries: Option<&AtomicU64>,
) -> Result<Snapshot, SqliteError> {
    let mut high: i64 = conn.query_row(
        "SELECT COALESCE(MAX(floor),0) FROM graph_high_water_floors WHERE scope_kind=? AND artifact_id=? AND branch=?",
        (scope_kind, artifact_id, branch), |row| row.get(0),
    )?;
    for sql in HIGH_WATER_SQL {
        let mut stmt = conn.prepare_cached(sql)?;
        if let Some(counter) = reader_queries {
            let _previous = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                Some(n.saturating_add(1))
            });
        }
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
    enrichment_at: Option<Snapshot>,
    table: &'static str,
    clauses: Vec<String>,
    params: Vec<Value>,
    keys: Vec<&'static str>,
    bulk: Option<BulkIdentities>,
}

/// The identities a bulk read asked for. A statement binds one window of them,
/// never the whole list: SQLite builds a temporary B-tree for the list and spills
/// it to a temp file once it outgrows the temp cache, and a read must not write.
struct BulkIdentities {
    /// Where the window's `json_each` clause sits among the read's clauses.
    clause: usize,
    /// Where the window's JSON list sits among the read's parameters.
    bind: usize,
    /// In byte order, which is SQLite's BINARY order, so windows ascend with the
    /// keyset and an identity is never in two of them except to resume it.
    ids: Vec<String>,
    /// Every identity before this one has returned all its rows.
    start: usize,
    /// Set when the last chunk held the cursor's identity alone, so the next
    /// statement reads on within that identity only. A window that re-binds it
    /// can only skip its earlier rows by reading them again, which makes one
    /// identity with many rows cost the square of its rows.
    within: Option<Within>,
    /// Within one identity, resume as [`Within::Tied`] then [`Within::Past`]
    /// rather than [`Within::Rest`]. The bundled engine ranges a row value that
    /// ends in the row id on its leading column only, so rows sharing that column
    /// would be read again by every chunk; an equality on the leading keys and a
    /// range on the last one seeks the cursor exactly.
    split_ties: bool,
}

/// Which rows of the cursor's identity a statement reading on within it takes.
/// Each set is the rows after the cursor in key order, so `Tied` then `Past`
/// together take what `Rest` takes, each row once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    /// Every row after the cursor on the remaining keys.
    Rest,
    /// The rows equal to the cursor on every remaining key but the last, after
    /// it on the last.
    Tied,
    /// The rows after the cursor on the remaining keys but the last.
    Past,
}

impl BulkIdentities {
    fn new(clause: usize, bind: usize, ids: &[NodeId]) -> Self {
        let mut ids: Vec<String> = ids.iter().map(|id| id.as_str().to_owned()).collect();
        ids.sort_unstable();
        ids.dedup();
        Self {
            clause,
            bind,
            ids,
            start: 0,
            within: None,
            split_ties: false,
        }
    }

    /// How a read that has just entered one identity resumes within it.
    fn entering(&self) -> Within {
        if self.split_ties {
            Within::Tied
        } else {
            Within::Rest
        }
    }

    /// Marks every identity up to and including `cursor`'s as fully returned.
    fn finish_identity(&mut self, cursor: Option<&[Value]>) -> Result<(), SqliteError> {
        match cursor.and_then(<[Value]>::first) {
            Some(Value::Text(cursor)) => {
                self.start = self.start.max(self.ids.partition_point(|id| id <= cursor));
                Ok(())
            }
            other => Err(SqliteError::CorruptRow(format!(
                "a bulk read's resume key is {:?}, not text",
                other.map(Value::data_type)
            ))),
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
        let clause = self.clauses.len();
        self.clauses.push(format!(
            "{} IN (SELECT value FROM json_each(?))",
            self.keys[0]
        ));
        self.bulk = Some(BulkIdentities::new(clause, self.params.len(), ids));
    }

    /// One chunk's statement. The key columns follow the projection, so a
    /// decoder reading the projection by position never sees them.
    ///
    /// Within one identity the statement names it by equality and resumes on the
    /// remaining keys alone, so the index seeks straight to the cursor: a range
    /// on the full key cannot seek once the first key is fixed by the list. A
    /// read that splits ties resumes on equalities and one range column instead;
    /// see [`BulkIdentities::split_ties`].
    fn chunk_sql(
        &self,
        after: Option<&[Value]>,
        limit: i64,
    ) -> Result<(String, Vec<Value>), SqliteError> {
        let mut clauses = self.clauses.clone();
        let mut params = self.params.clone();
        let keys = self.keys.join(", ");
        match (&self.bulk, after) {
            (
                Some(
                    bulk @ BulkIdentities {
                        within: Some(within),
                        ..
                    },
                ),
                Some(after),
            ) => {
                let within = *within;
                let (Some((identity, rest)), Some((_, rest_keys))) =
                    (after.split_first(), self.keys.split_first())
                else {
                    return Err(SqliteError::CorruptRow(
                        "a bulk read resumed within an identity without a key".to_owned(),
                    ));
                };
                if limit < 0 {
                    return Err(SqliteError::CorruptRow(format!(
                        "a bulk read's chunk limit is {limit}"
                    )));
                }
                let least = if within == Within::Rest { 1 } else { 2 };
                if !matches!(identity, Value::Text(_))
                    || rest.len() < least
                    || rest.len() != rest_keys.len()
                {
                    return Err(SqliteError::CorruptRow(format!(
                        "a bulk read's resume key {:?} does not match its keys {:?}",
                        after.iter().map(Value::data_type).collect::<Vec<_>>(),
                        self.keys
                    )));
                }
                clauses.remove(bulk.clause);
                clauses.push(format!("{} = ?", self.keys[0]));
                params.push(identity.clone());
                let last = rest.len() - 1;
                let (on, values) = match within {
                    Within::Rest => (rest_keys, rest),
                    Within::Tied => {
                        for (key, value) in rest_keys[..last].iter().zip(&rest[..last]) {
                            clauses.push(format!("{key} = ?"));
                            params.push(value.clone());
                        }
                        (&rest_keys[last..], &rest[last..])
                    }
                    Within::Past => (&rest_keys[..last], &rest[..last]),
                };
                if let [key] = on {
                    clauses.push(format!("{key} > ?"));
                } else {
                    let marks = vec!["?"; values.len()].join(", ");
                    clauses.push(format!("({}) > ({marks})", on.join(", ")));
                }
                params.extend(values.iter().cloned());
            }
            _ => {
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
            }
        }
        let order = self
            .keys
            .iter()
            .map(|key| format!("{key} ASC"))
            .collect::<Vec<_>>()
            .join(", ");
        params.push(Value::Integer(limit));
        Ok((
            format!(
                "SELECT {}, {keys} FROM {} {} ORDER BY {order} LIMIT ?",
                historical_enrichment_projection(self.projection, self.enrichment_at),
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
        let window_end = match &self.read.bulk {
            Some(bulk) if bulk.within.is_none() => {
                Some(bulk.window(self.after.as_deref(), self.chunk_rows)?.end)
            }
            _ => None,
        };
        let (sql, params) = self
            .read
            .chunk_sql(self.after.as_deref(), self.chunk_rows)?;
        #[cfg(test)]
        record_issued_statement(&sql);
        #[cfg(test)]
        record_issued_params(&params);
        let decode = Arc::clone(&self.decode);
        let keys = self.read.keys.clone();
        let (chunk, first_key, last_key) = self
            .handle
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut chunk = Vec::new();
                let mut first_key = None;
                let mut last_key = None;
                while let Some(row) = rows.next()? {
                    chunk.push(decode(row)?);
                    let key = chunk_row_key(row, &keys, keys.len())?;
                    if first_key.is_none() {
                        first_key = key.first().cloned();
                    }
                    last_key = Some(key);
                }
                Ok((chunk, first_key, last_key))
            })
            .await?;
        // A short chunk is the last one; a full chunk may have been the last
        // too, and the next, empty, chunk says so.
        let short = i64::try_from(chunk.len()).is_ok_and(|fetched| fetched < self.chunk_rows);
        self.exhausted = short;
        self.buffered.extend(chunk);
        let Some(bulk) = self.read.bulk.as_mut() else {
            if last_key.is_some() {
                self.after = last_key;
            }
            return Ok(());
        };
        match bulk.within {
            Some(Within::Tied) => {
                // A short chunk ends the rows tied with the cursor, so the rows
                // after them come next, from the same cursor; a full one moves
                // the cursor within the tie.
                bulk.within = Some(if short { Within::Past } else { Within::Tied });
                self.exhausted = false;
                if last_key.is_some() {
                    self.after = last_key;
                }
                return Ok(());
            }
            Some(Within::Past) if !short => {
                // Rows tied with the new cursor can run on past this chunk.
                bulk.within = Some(Within::Tied);
                if last_key.is_some() {
                    self.after = last_key;
                }
                return Ok(());
            }
            Some(Within::Rest | Within::Past) if short => {
                // The cursor's identity has no rows left, and every identity
                // after it is unread, so the next window needs no keyset clause.
                bulk.finish_identity(self.after.as_deref())?;
                bulk.within = None;
                self.after = None;
                self.exhausted = bulk.start == bulk.ids.len();
                return Ok(());
            }
            // A window, or a full chunk of the rest of one identity, goes on below.
            Some(Within::Rest | Within::Past) | None => {}
        }
        // On a bulk read a short chunk ends only its window, and an empty one
        // can be a run of absent identities with rows still after it.
        if let Some(end) = window_end {
            if short {
                bulk.start = end;
            }
            self.exhausted = short && end == bulk.ids.len();
        }
        if !short && bulk.within.is_none() {
            let last_identity = last_key.as_ref().and_then(|key| key.first());
            if self.read.keys.len() > 1
                && first_key.is_some()
                && first_key.as_ref() == last_identity
            {
                bulk.within = Some(bulk.entering());
            }
        }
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
fn node_predicates(q: &NodeQuery) -> (Vec<String>, Vec<Value>) {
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

    // Denormalized `file_path` equality (SPEC §6.7.5:1589) — with `scope`
    // present this rides `idx_nodes_open_by_file` (scope triple + file_path,
    // partial on `version_end IS NULL`), the index backing the GDD
    // intersection re-ingest's "every open node in this file" read.
    if let Some(file_path) = &q.file_path {
        clauses.push("file_path = ?".to_string());
        params.push(Value::Text(file_path.as_str().to_string()));
    }

    push_snapshot_predicate(&mut clauses, &mut params, q.snapshot, NODE_IDENTITY);

    (clauses, params)
}

/// Builds the `WHERE` predicate clauses + bound params shared by every
/// `edges`/`edges_page` query, from `q`'s filters.
fn edge_predicates(q: &EdgeQuery) -> (Vec<String>, Vec<Value>) {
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

    push_snapshot_predicate(&mut clauses, &mut params, q.snapshot, EDGE_IDENTITY);

    (clauses, params)
}

/// Outer table + temporal-identity columns a D6 committed-successor subquery
/// correlates on. `table` = the UNALIASED outer table these predicates filter
/// (`node_predicates`/`edge_predicates` always emit `FROM nodes`/`FROM edges`
/// with no alias), so a correlated `succ.<col> = <table>.<col>` reference
/// resolves to the outer row. `identity_cols` = the columns forming a row's
/// temporal identity — the SAME set as `idx_{nodes,edges}_identity` (which the
/// planner rides to locate the outer row). The correlated `succ` successor probe
/// is index-covered by the PK autoindex over identity + `version_start`
/// (`EXPLAIN QUERY PLAN`: `SEARCH succ USING COVERING INDEX
/// sqlite_autoindex_{table}_1` on `node_id=? AND version_start` range) — no
/// full-scope scan either way.
#[derive(Clone, Copy)]
struct SnapshotIdentity {
    table: &'static str,
    identity_cols: &'static [&'static str],
}

/// Node temporal identity (scope triple + `node_id`): the leading columns of
/// the `nodes` primary key.
const NODE_IDENTITY: SnapshotIdentity = SnapshotIdentity {
    table: "nodes",
    identity_cols: &["scope_kind", "artifact_id", "branch", "node_id"],
};

/// Edge temporal identity (scope triple + edge quad): the leading columns of
/// the `edges` primary key.
const EDGE_IDENTITY: SnapshotIdentity = SnapshotIdentity {
    table: "edges",
    identity_cols: &[
        "scope_kind",
        "artifact_id",
        "branch",
        "from_id",
        "to_id",
        "edge_family",
        "relation_kind",
    ],
};

/// D6 committed-successor `EXISTS` probe for the working-end-stamp honor
/// disjunct of a COMMITTED `At(v)` read. A committed original closed at a
/// not-yet-promoted WORKING end-stamp is honored ONLY while NO COMMITTED
/// successor of the SAME identity has already superseded it at-or-before `v`:
///
/// - P1 (open working successor, `version_start % SCALE != 0`) is NOT committed
///   → probe is empty → guard passes → the committed original stays resolvable
///   mid-session (the locked P1-no-vanish contract).
/// - P8 (stranded band-(N-k) first-edit-close residue sitting below a LATER
///   committed truth: a committed row with `version_start % SCALE = 0` AND
///   `> this.version_start` AND `<= v`) → probe non-empty → guard fails → the
///   stale residue stops double-resolving, leaving EXACTLY the later truth.
///
/// The discriminator compares `succ.version_start > this.version_START` (NOT
/// `> this.version_end`): the residue's `version_end` is itself a WORKING close
/// stamp that can sit ABOVE the later committed truth's `version_start` (a
/// same-band boundary — residue `[committed(1), working(N,1))` vs truth
/// `[committed(N), ∞)`, where `working(N,1) = N*SCALE+1 > N*SCALE`), so an
/// end-anchored probe would miss that successor and double-resolve. The
/// committed successor is defined by starting strictly ABOVE the residue's own
/// start, not above its working close — the truth's committed `version_start` is
/// the correct lower bound. A same-identity open working successor (P1,
/// `% SCALE != 0`) is excluded by the committed `% SCALE = 0` filter, so P1's
/// mid-session no-vanish is preserved.
///
/// Correlates on the full temporal identity via the unaliased outer table (the
/// outer row rides `idx_{table}_identity`; the correlated `succ` probe rides the
/// PK autoindex over identity + `version_start`). Emits two `?` placeholders — `SCALE` then
/// `v` — the caller must bind in that order; zero string interpolation of any
/// runtime value (`table`/`identity_cols` are compile-time literals).
fn committed_successor_exists_sql(id: SnapshotIdentity) -> String {
    let correlate = id
        .identity_cols
        .iter()
        .map(|c| format!("succ.{c} = {}.{c}", id.table))
        .collect::<Vec<_>>()
        .join(" AND ");
    format!(
        "EXISTS (SELECT 1 FROM {table} succ WHERE {correlate} \
           AND succ.version_start % ? = 0 \
           AND succ.version_start > {table}.version_start \
           AND succ.version_start <= ?)",
        table = id.table
    )
}

/// Shared HEAD-vs-typed-[`SnapshotPredicate`] filter (SPEC §3.1.2 typed
/// temporal predicates). `None` selects the open (HEAD) window (`version_end
/// IS NULL`); a `Some(pred)` maps each comparator to bound-parameterized SQL:
///
/// - [`At(v)`](SnapshotPredicate::At) — POINT-IN-TIME: the row whose half-open
///   window `[version_start, version_end)` contains `v` (`version_start <= v`
///   AND (`version_end IS NULL` OR `version_end > v`)), including a closed
///   history row. This is the `as_of` read. When `v` is itself a COMMITTED
///   snapshot (`v % SCALE == 0`) it is a release-history question and gains TWO
///   coherence guards (DL-69 ruling 3 + DL-70 item d):
///   1. the `version_end` guard honors ONLY committed end-stamps — a WORKING
///      `version_end` (`>= SCALE`, off a boundary) is a not-yet-promoted
///      first-edit close, so the committed original stays resolvable at a
///      committed `as_of` (the P1 vanish: a first-edited identity must still
///      return its committed truth mid-session; post-promote the close becomes a
///      committed `(N+1)*SCALE` stamp and hides normally). D6: that
///      working-end-stamp honor is itself narrowed by a correlated
///      [`committed_successor_exists_sql`] `NOT EXISTS` — honored ONLY while no
///      COMMITTED successor of the same identity already supersedes the row
///      at-or-before `v`, so a STRANDED band-(N-k) first-edit-close residue
///      below a LATER committed truth (P8) stops double-resolving while P1's
///      open (non-committed) working successor keeps it resolvable;
///   2. the working-band overlay is EXCLUDED by `version_start` (see
///      [`push_exclude_working_band`]) — a fresh `working(1,1)` row's
///      `[SCALE+1, ∞)` window must NOT surface as a RETRO ghost at a later
///      committed point.
///
///   A WORKING query point (`v % SCALE != 0`) skips BOTH — a working-pinned read
///   resolves its own in-flight overlay row through the plain half-open window.
/// - the four INEQUALITIES compare the row's `version_start` (the snapshot it
///   became current at), so a single identity can yield MULTIPLE historical
///   rows — `<` → `version_start < v`, `<=` → `version_start <= v`, `>` →
///   `version_start > v`, `>=` → `version_start >= v`. Each is ADDITIONALLY
///   restricted to COMMITTED-band rows (`version_start % SCALE = 0`, see
///   [`push_committed_only`]): a range/history read is a release-lineage
///   question, and an in-flight GDD working-band row (F2) must NOT leak into
///   it — nor across a lagom snapshot-bound authority pin.
///
/// Every bound is a `Value::Integer` param (never string-interpolated) —
/// injection-safe, matching the rest of this module. An exhaustive `match` so
/// a new comparator forces this builder to be revisited (no silent HEAD
/// fallthrough).
fn push_snapshot_predicate(
    clauses: &mut Vec<String>,
    params: &mut Vec<Value>,
    pred: Option<SnapshotPredicate>,
    id: SnapshotIdentity,
) {
    let pending_start = applied_candidate_exists_sql(id.table, "version_start");
    clauses.push(format!("NOT {pending_start}"));
    match pred {
        None => {
            let pending_close = applied_candidate_exists_sql(id.table, "version_end");
            clauses.push(format!("(version_end IS NULL OR {pending_close})"));
        }
        Some(SnapshotPredicate::At(v)) => {
            clauses.push("version_start <= ?".to_string());
            params.push(Value::Integer(v.value()));
            if v.is_committed() {
                // COMMITTED as_of (DL-69 r3 + DL-70 item d + D6). The version_end
                // guard honors ONLY committed end-stamps: a WORKING `version_end`
                // (`>= SCALE`, off a `SCALE` boundary) is a not-yet-promoted
                // first-edit close, so it must NOT hide the committed original
                // from committed time-travel (the P1 vanish — a first-edited
                // identity closed at `working(N,1)` must still resolve its
                // committed truth at `At(committed(*))` mid-session; post-promote
                // that close is re-stamped to `(N+1)*SCALE` and hides normally,
                // coordinated with W11-1's promote re-stamp). D6 narrows that
                // honor: a working end-stamp is honored ONLY while no COMMITTED
                // successor of the SAME identity already supersedes it at-or-before
                // `v` (correlated `NOT EXISTS`) — P1's open working successor is
                // NOT committed so the original stays resolvable, but a STRANDED
                // band-(N-k) first-edit-close residue sitting below a LATER
                // committed truth (P8) stops double-resolving. Then the RETRO-ghost
                // guard excludes the in-flight overlay by `version_start`.
                // The ordinary `version_end > v` arm honors ONLY COMMITTED
                // end-stamps (`% SCALE = 0`); ALL working end-stamps route through
                // the successor-guarded disjunct below. Without the `% SCALE = 0`
                // restriction a working close stamp `version_end = N*SCALE+1 > v`
                // would resolve here unconditionally (short-circuiting the guard),
                // double-resolving a stranded residue alongside its committed
                // successor at a same-band boundary `At(committed(N))`.
                let successor_exists = committed_successor_exists_sql(id);
                clauses.push(format!(
                    "(version_end IS NULL OR (version_end > ? AND version_end % ? = 0) \
                       OR (version_end >= ? AND version_end % ? <> 0 \
                            AND NOT {successor_exists}))"
                ));
                params.push(Value::Integer(v.value())); // version_end > ?
                params.push(Value::Integer(Snapshot::SCALE)); // version_end % ? = 0
                params.push(Value::Integer(Snapshot::SCALE)); // version_end >= ?
                params.push(Value::Integer(Snapshot::SCALE)); // version_end % ? <> 0
                params.push(Value::Integer(Snapshot::SCALE)); // succ.version_start % ?
                params.push(Value::Integer(v.value())); // succ.version_start <= ?
                push_exclude_working_band(clauses, params);
            } else {
                // WORKING query point — a working-pinned read that DOES resolve
                // its own in-flight overlay row: plain half-open window.
                clauses.push("(version_end IS NULL OR version_end > ?)".to_string());
                params.push(Value::Integer(v.value()));
            }
        }
        Some(SnapshotPredicate::Before(v)) => {
            clauses.push("version_start < ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::AtOrBefore(v)) => {
            clauses.push("version_start <= ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::After(v)) => {
            clauses.push("version_start > ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::AtOrAfter(v)) => {
            clauses.push("version_start >= ?".to_string());
            params.push(Value::Integer(v.value()));
            push_committed_only(clauses, params);
        }
        Some(SnapshotPredicate::ClosedAfter(v)) => {
            let pending_close = applied_candidate_exists_sql(id.table, "version_end");
            clauses.push(format!("NOT {pending_close}"));
            // Only a COMMITTED close counts: a working end-stamp is an
            // in-flight GDD edit that may yet be abandoned.
            clauses.push(
                "version_end IS NOT NULL AND version_end > ? AND version_end % ? = 0".to_string(),
            );
            params.push(Value::Integer(v.value()));
            params.push(Value::Integer(Snapshot::SCALE));
            push_committed_only(clauses, params);
        }
    }
}

/// Restricts an inequality (release-range / history) read to COMMITTED-band
/// rows only — `version_start % SCALE = 0` (F2 falsification fix). Working-band
/// rows (`version_start % SCALE != 0`) are in-flight GDD edit state; they MUST
/// stay invisible to `Before`/`AtOrBefore`/`After`/`AtOrAfter` so uncommitted
/// keystrokes never surface in a release range, a history walk, or a
/// lagom-pinned snapshot-bound authority read. `Snapshot::SCALE` is a
/// compile-time constant but passed as a bound `Value::Integer` param to keep
/// this module's zero-string-interpolation posture uniform.
fn push_committed_only(clauses: &mut Vec<String>, params: &mut Vec<Value>) {
    clauses.push("version_start % ? = 0".to_string());
    params.push(Value::Integer(Snapshot::SCALE));
}

/// Excludes GDD working-band rows from a COMMITTED `At` point-in-time read
/// (DL-69 ruling 3). A working-band row is `version_start >= SCALE AND
/// version_start % SCALE != 0` (the ratified band-≥1 overlay); the complement
/// `version_start < SCALE OR version_start % SCALE = 0` KEEPS both committed
/// rows AND legacy band-0 raw committed content (`version_start ∈ 1..SCALE`),
/// dropping ONLY the in-flight overlay. Distinct from [`push_committed_only`]
/// (used by the inequality range comparators), which is stricter: a range read
/// asks a release-lineage question and also excludes legacy raw rows, whereas a
/// committed point-in-time read is answerable from committed OR legacy-raw
/// history and must not silently hide the latter. Both `SCALE` bounds are
/// `Value::Integer` params, matching this module's zero-string-interpolation
/// posture.
fn push_exclude_working_band(clauses: &mut Vec<String>, params: &mut Vec<Value>) {
    clauses.push("(version_start < ? OR version_start % ? = 0)".to_string());
    params.push(Value::Integer(Snapshot::SCALE));
    params.push(Value::Integer(Snapshot::SCALE));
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
/// `version_start` — so every chunk, scoped or not, seeks that index to its
/// resume point. Keyed any other way, an unscoped chunk scans and sorts the
/// whole table, and a drain costs the square of the table.
fn node_keyset_read(q: &NodeQuery, projection: &'static str) -> KeysetRead {
    let (clauses, params) = node_predicates(q);
    let mut keys = Vec::new();
    if q.scope.is_none() {
        keys.extend(["scope_kind", "artifact_id", "branch"]);
    }
    keys.push("node_id");
    if selects_several_windows(q.snapshot) {
        keys.push("version_start");
    }
    KeysetRead {
        projection,
        enrichment_at: match q.snapshot {
            Some(SnapshotPredicate::At(at)) => Some(at),
            _ => None,
        },
        table: "nodes",
        clauses,
        params,
        keys,
        bulk: None,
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

/// The open rows of `scope` whose id starts with `prefix`, as a range the primary
/// key can seek.
fn id_prefix_read(scope: &Scope, prefix: &str) -> KeysetRead {
    let mut read = node_keyset_read(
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

/// The stream read over `edges` for `q`; see [`node_keyset_read`].
fn edge_keyset_read(q: &EdgeQuery) -> KeysetRead {
    let (clauses, params) = edge_predicates(q);
    let mut keys = Vec::new();
    if q.scope.is_none() {
        keys.extend(["scope_kind", "artifact_id", "branch"]);
    }
    keys.extend(["from_id", "to_id", "edge_family", "relation_kind"]);
    if selects_several_windows(q.snapshot) {
        keys.push("version_start");
    }
    KeysetRead {
        projection: EDGE_COLUMNS,
        enrichment_at: None,
        table: "edges",
        clauses,
        params,
        keys,
        bulk: None,
    }
}

fn bulk_edge_keyset_read(
    scope: &Scope,
    ids: &[NodeId],
    incoming: bool,
    kinds: &[String],
    at: Snapshot,
) -> KeysetRead {
    let mut read = edge_keyset_read(&EdgeQuery {
        scope: Some(scope.clone()),
        kinds: kinds.iter().map(|kind| kind.as_str().into()).collect(),
        snapshot: Some(SnapshotPredicate::At(at)),
        ..Default::default()
    });
    if incoming {
        // The keys are `idx_edges_into`'s own order after the scope, with the row
        // id it ends in, so no statement sorts and one busy target resumes by a
        // seek on `version_start` and the row id. An upsert keeps a row's id, and
        // a row a later commit adds opens after the pin, so a write between chunks
        // neither repeats nor drops a row the pin selects.
        read.table = "edges INDEXED BY idx_edges_into";
        read.keys = vec!["to_id", "version_start", "rowid"];
    } else {
        // The primary key leads with `from_id` and orders the keys, so each window
        // seeks its sources and needs no sort.
        read.clauses = pinned_start_not_seekable(&read.clauses);
    }
    read.restrict_to_identities(ids);
    if let Some(bulk) = read.bulk.as_mut() {
        bulk.split_ties = incoming;
    }
    read
}

/// `clauses` with a pinned read's `version_start <= ?` bound kept out of index
/// choice. Left usable, it makes the planner prefer a range over every edge of
/// the scope, through `idx_edges_opened`, to the primary key's seek on `from_id`:
/// each statement then reads the whole scope and sorts what it keeps.
fn pinned_start_not_seekable(clauses: &[String]) -> Vec<String> {
    clauses
        .iter()
        .map(|clause| {
            if clause == "version_start <= ?" {
                "+version_start <= ?".to_owned()
            } else {
                clause.clone()
            }
        })
        .collect()
}

/// Whether `pred` can select more than one window of one identity, which is
/// what decides whether `version_start` belongs in a stream's keys.
///
/// HEAD and a point-in-time read select at most one window per identity, and
/// keying them on the identity alone is what keeps a revision committed
/// between two chunks from yielding one node twice: its successor window
/// shares the identity the stream already passed. A range read selects every
/// window it covers, so it needs `version_start` to tell them apart.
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
/// [`NodeId`] has no public raw-string constructor (deliberately — see its
/// own module doc: every ID goes through [`NodeIdBuilder`] so producers
/// can't hand-format an ID inconsistently with the rest of the workspace).
/// A stored ID string is always exactly what [`NodeIdBuilder`] itself would
/// produce: `"<artifact_id>@<branch>"`, optionally followed by
/// `"/<single-segment-rest>"` (`NodeIdBuilder::segment` concatenates its
/// argument verbatim after one `/`, so the remainder — even if it embeds
/// further `/`s — round-trips as one `segment()` call). This function
/// re-derives that exact same prefix+segment split and replays it through
/// the real builder, so the reconstructed [`NodeId`] is byte-identical to
/// the one [`crate::apply`] originally wrote, using only the public API.
pub(crate) fn parse_node_id(raw: &str) -> Result<NodeId, SqliteError> {
    let at = raw
        .find('@')
        .ok_or_else(|| SqliteError::CorruptRow(format!("stored node id missing '@': {raw:?}")))?;
    let artifact_id = &raw[..at];
    let after_at = &raw[at + 1..];

    let (branch, rest) = match after_at.find('/') {
        Some(slash) => (&after_at[..slash], Some(&after_at[slash + 1..])),
        None => (after_at, None),
    };

    let artifact = ArtifactRef::new(artifact_id, branch)
        .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
    let builder = NodeIdBuilder::new(&artifact);
    Ok(match rest {
        Some(segment) => builder.segment(segment).build(),
        None => builder.build(),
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

/// Shared pinned hydration keeps compound reads on the ordinary At contract.
pub(crate) fn node_at_on(
    conn: &rusqlite::Connection,
    scope: &Scope,
    id: &NodeId,
    at: Snapshot,
) -> Result<Node, SqliteError> {
    let query = NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::At(at)),
        ..NodeQuery::default()
    };
    let (mut clauses, mut params) = node_predicates(&query);
    clauses.push("node_id = ?".to_owned());
    params.push(Value::Text(id.to_string()));
    let sql = format!(
        "SELECT {} FROM nodes WHERE {}",
        historical_enrichment_projection(NODE_COLUMNS, Some(at)),
        clauses.join(" AND ")
    );
    let mut statement = conn.prepare(&sql)?;
    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
    let row = rows.next()?.ok_or_else(|| SqliteError::NodeNotFound {
        scope: scope.clone(),
        id: id.clone(),
    })?;
    let node = row_to_node(row)?;
    if rows.next()?.is_some() {
        return Err(SqliteError::CorruptRow(format!(
            "ambiguous node {id} in {scope:?} at {at:?}"
        )));
    }
    Ok(node)
}

/// What drives the card rows of one facts statement.
#[derive(Clone, Copy)]
enum CardFactsDriver {
    /// The one card the bound value names.
    OneId,
    /// The open cards of the one column the bound value names.
    OneColumn,
}

/// Whether a card's statement walks its thread for the card's activity.
#[derive(Clone, Copy)]
enum CardThread {
    /// Each of the card's `on` edges and their answers, for its activity.
    Read,
    /// None of them, so the statement costs the same whatever the thread holds.
    Skip,
}

/// Builds the one statement a selection of cards runs per card.
type CardRowsQuery = fn(&Scope, Snapshot, bool, CardFactsDriver) -> (String, Vec<Value>);

/// Stands in a thread's activity for a row an open edge names and no row holds. One
/// aggregate carries both answers, so each edge is walked once. No write stamps this
/// value: it is the far end of the snapshot range.
const MISSING_THREAD_ENDPOINT: i64 = i64::MAX;

/// The card-id placeholders, and so the result columns, of the files statement: files
/// on the card, on its items and on their answers.
const FILES_CARD_BINDS: usize = 3;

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
    diagnostics: &crate::read_diagnostics::ReadDiagnostics,
) -> Result<Vec<String>, SqliteError> {
    let (sql, mut params) = node_ids_starting_query(scope, start);
    let mut statement = conn.prepare(&sql)?;
    let mut ids = Vec::new();
    loop {
        diagnostics.count(crate::read_diagnostics::ReadEvent::IdSeek);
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
fn row_to_node(row: &Row<'_>) -> Result<Node, SqliteError> {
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
    let version_start: i64 = row.get(7)?;
    let version_end: Option<i64> = row.get(8)?;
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
    let own_content_fingerprint = row
        .get::<_, Option<String>>(16)?
        .map(|raw| {
            serde_json::from_value::<hylla_model::OwnContentFingerprint>(serde_json::Value::String(
                raw,
            ))
            .map_err(|error| SqliteError::CorruptRow(error.to_string()))
        })
        .transpose()?;

    let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
    let id = parse_node_id(&node_id)?;
    let locator = locator_json
        .map(|json| serde_json::from_str::<Locator>(&json))
        .transpose()?;
    let enrichment = row
        .get::<_, Option<String>>(9)?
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
            own_content_fingerprint,
        },
        version: SnapshotWindow {
            version_start: Snapshot::new(version_start),
            version_end: version_end.map(Snapshot::new),
        },
        enrichment,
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
    let version_start: i64 = row.get(10)?;
    let version_end: Option<i64> = row.get(11)?;
    // NULL veracity → `None`; production never writes `Some` on edges yet
    // (DL-33 OQ2, EG1-gated), but the column round-trips faithfully regardless.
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
            version_start: Snapshot::new(version_start),
            version_end: version_end.map(Snapshot::new),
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

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use futures::StreamExt;
    use hylla_model::{
        ApplyReport, ArtifactRef, ChangeSet, ConfidenceTier as Tier, Snapshot, SnapshotPredicate,
    };
    use hylla_test_support::fixtures::{make_changeset, make_many_nodes, make_node, test_artifact};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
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
            assert_eq!(rows[0].version.version_start, expected);
        }
    }

    /// Every edge read counts each row it maps, once, across chunks and pages, so a
    /// cost test sees an edge walk the payload counter cannot. Edge reads map no node.
    #[tokio::test]
    async fn edge_streams_count_each_mapped_row() {
        use futures::TryStreamExt;

        // Past one chunk, so a count lost or repeated at a chunk edge shows.
        const IDENTITIES: usize = 300;
        let storage = store().await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let keys: Vec<_> = (0..IDENTITIES).map(|i| format!("k-{i:05}")).collect();
        let (_source, ids) = seed_identities(&storage, &artifact, &keys, at).await;
        let identities = u64::try_from(IDENTITIES).expect("count");
        let payload_before = storage.reader_payload_row_count();

        let before = storage.reader_edge_row_count();
        let rows: Vec<_> = storage
            .edges_by_ids_at(&scope, &ids, true, &[], at)
            .try_collect()
            .await
            .expect("incoming");
        assert_eq!(rows.len(), IDENTITIES);
        assert_eq!(
            storage.reader_edge_row_count() - before,
            identities,
            "edges_by_ids_at"
        );

        let before = storage.reader_edge_row_count();
        let rows: Vec<_> = storage
            .work_receipt_edges_at(&scope, &ids, &["reader".to_owned()], at)
            .try_collect()
            .await
            .expect("receipts");
        assert_eq!(rows.len(), IDENTITIES);
        assert_eq!(
            storage.reader_edge_row_count() - before,
            identities,
            "work_receipt_edges_at"
        );

        let every = EdgeQuery {
            scope: Some(scope.clone()),
            ..EdgeQuery::default()
        };
        let before = storage.reader_edge_row_count();
        let rows: Vec<_> = storage
            .edges(every.clone())
            .try_collect()
            .await
            .expect("edges");
        assert_eq!(rows.len(), 2 * IDENTITIES);
        assert_eq!(
            storage.reader_edge_row_count() - before,
            2 * identities,
            "edges"
        );

        let before = storage.reader_edge_row_count();
        let page = storage
            .edges_page(every, NonZeroU32::new(10).expect("limit"), None)
            .await
            .expect("page");
        assert_eq!(page.items.len(), 10);
        // A page maps one row past its limit, to learn it was cut.
        assert_eq!(storage.reader_edge_row_count() - before, 11, "edges_page");

        assert_eq!(
            storage.reader_payload_row_count(),
            payload_before,
            "an edge read maps no node payload"
        );
        assert_eq!(
            storage.clone().reader_edge_row_count(),
            storage.reader_edge_row_count(),
            "clones share the count"
        );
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
                version_start: at,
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
                version_start: item.version.version_start,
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
        let storage = store().await;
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
                        version_start: at,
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
        let storage = store().await;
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
        // An incoming read orders by target, then by `idx_edges_into`'s own order
        // within a target, so only the target order and the set are its promise.
        let incoming_pairs = |found: Vec<Edge>, label: &str| {
            let mut pairs: Vec<(NodeId, NodeId)> =
                found.into_iter().map(|e| (e.to, e.from)).collect();
            assert!(
                pairs
                    .windows(2)
                    .all(|w| w[0].0.as_str().as_bytes() <= w[1].0.as_str().as_bytes()),
                "{label}: targets in SQL order"
            );
            in_order(&mut pairs);
            pairs
        };
        for position in [0, CHUNK - 1, CHUNK, CHUNK + 43] {
            let storage = store().await;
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
            let label = format!("incoming, hub at {position}");
            assert_drain_windows(&label, &requested);
            assert_eq!(incoming_pairs(found, &label), into, "{label}");
            let _ = take_issued_params();
            let found: Vec<_> = storage
                .work_receipt_edges_at(&scope, &requested, &["reader".into()], at)
                .try_collect()
                .await
                .expect("receipts");
            let label = format!("receipts, hub at {position}");
            assert_drain_windows(&label, &requested);
            assert_eq!(incoming_pairs(found, &label), into, "{label}");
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
            let label = format!("receipts ready, hub at {position}");
            assert_drain_windows(&label, &requested);
            assert_eq!(incoming_pairs(found, &label), into, "{label}");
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
            .map(|node| (node.core.id, node.version.version_start, node.core.content))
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
            .filter(|node| node.version.version_start == later)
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

        let storage = store().await;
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

        let storage = store().await;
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
        let storage = store().await;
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
            let storage = store().await;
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
                &scope,
                at,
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
            let storage = store().await;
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
            let read = SqliteStorage::work_addressed_read(scope.clone(), at, vec!["reader".into()]);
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

        let storage = store().await;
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
        let storage = store().await;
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
                version_start: pin,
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
        let storage = store().await;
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
                        version_start: pin,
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
        let bulk = BulkIdentities::new(0, 0, &[]);
        assert!(matches!(
            bulk.window(Some(&[Value::Integer(1)]), 8),
            Err(SqliteError::CorruptRow(_))
        ));
    }

    #[test]
    fn bulk_identity_bind_preserves_receipt_suffix_parameters() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let ids: Vec<_> = (0..600)
            .rev()
            .map(|n| {
                NodeIdBuilder::new(&artifact)
                    .segment(format!("id-{n:04}"))
                    .build()
            })
            .collect();
        let recipients = vec!["reader".to_owned()];
        let read = SqliteStorage::work_receipt_edge_read(
            &scope,
            &ids,
            &recipients,
            Snapshot::committed(1).expect("pin"),
        );
        let bind = read.bulk.as_ref().expect("bulk identities").bind;
        let (_, params) = read.chunk_sql(None, 256).expect("SQL");
        let Value::Text(json) = &params[bind] else {
            panic!("JSON identities")
        };
        let window: Vec<String> = serde_json::from_str(json).expect("identities");
        let mut expected: Vec<_> = ids.iter().map(ToString::to_string).collect();
        expected.sort();
        assert_eq!(window, expected[..256]);
        assert_eq!(&params[..bind], &read.params[..bind]);
        assert_eq!(&params[bind + 1..params.len() - 1], &read.params[bind..]);
        assert_eq!(params.last(), Some(&Value::Integer(256)));
    }

    #[tokio::test]
    async fn bulk_reads_cross_sparse_unsorted_duplicate_identity_windows() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let nodes: Vec<_> = ["b-present", "m-present"]
            .into_iter()
            .map(|key| make_node(&artifact, key, at.value()))
            .collect();
        let expected: Vec<_> = nodes.iter().map(|node| node.core.id.clone()).collect();
        apply(&storage, make_changeset(scope.clone(), nodes)).await;
        let mut requested: Vec<_> = ["a", "c", "z"]
            .into_iter()
            .flat_map(|prefix| {
                let artifact = &artifact;
                (0..600).map(move |n| {
                    NodeIdBuilder::new(artifact)
                        .segment(format!("{prefix}-absent-{n:04}"))
                        .build()
                })
            })
            .collect();
        requested.extend(expected.iter().cloned());
        requested.reverse();
        requested.extend(requested.clone());
        let found = drain(storage.nodes_by_ids_at(&scope, &requested, at)).await;
        assert_eq!(
            found
                .into_iter()
                .map(|node| node.core.id)
                .collect::<Vec<_>>(),
            expected
        );
        let found = drain(storage.work_validation_nodes_at(&scope, &requested, at)).await;
        assert_eq!(
            found
                .into_iter()
                .map(|node| node.core.id)
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[tokio::test]
    async fn pinned_bulk_drain_keeps_boundary_rows_across_a_write() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let later = Snapshot::committed(2).expect("later");
        let nodes: Vec<_> = (0..513)
            .map(|n| make_node(&artifact, &format!("boundary-{n:04}"), at.value()))
            .collect();
        let ids: Vec<_> = nodes.iter().map(|node| node.core.id.clone()).collect();
        apply(&storage, make_changeset(scope.clone(), nodes)).await;
        let mut stream = storage.nodes_by_ids_at(&scope, &ids, at);
        let first = stream.next().await.expect("first").expect("node");
        let revised = [0, 100, 255, 256, 512]
            .into_iter()
            .map(|n| {
                let mut node = make_node(&artifact, &format!("boundary-{n:04}"), later.value());
                node.core.content = Some("revised boundary content".into());
                node
            })
            .collect();
        apply(&storage, make_changeset(scope.clone(), revised)).await;
        let found: Vec<_> = std::iter::once(first).chain(drain(stream).await).collect();
        assert_eq!(
            found
                .iter()
                .map(|node| node.core.id.clone())
                .collect::<Vec<_>>(),
            ids
        );
        assert!(found.iter().all(|node| node.version.version_start == at));
        let moved = drain(storage.nodes_by_ids_at(&scope, &ids, later)).await;
        assert_eq!(
            moved
                .iter()
                .filter(|node| node.version.version_start == later)
                .count(),
            5
        );
        for count in [256, 257, 512, 513] {
            assert_eq!(
                drain(storage.nodes_by_ids_at(&scope, &ids[..count], at))
                    .await
                    .len(),
                count
            );
        }
    }

    #[tokio::test]
    async fn bulk_edges_keep_high_fanout_at_identity_window_boundaries() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        let mut ids = Vec::new();
        let mut expected = Vec::new();
        for n in 0..300 {
            let key = format!("hub-{n:04}");
            let node = make_node(&artifact, &key, at.value());
            ids.push(node.core.id.clone());
            nodes.push(node);
            for j in 0..if [0, 255, 256, 299].contains(&n) {
                600
            } else {
                1
            } {
                let neighbour = format!("peer-{n:04}-{j:04}");
                nodes.push(make_node(&artifact, &neighbour, at.value()));
                let edge = edge_between(&artifact, &key, &neighbour, at.value());
                expected.push((edge.from.clone(), edge.to.clone()));
                edges.push(edge);
                edges.push(edge_between(&artifact, &neighbour, &key, at.value()));
            }
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        apply(&storage, changes).await;
        ids.reverse();
        ids.extend(ids.clone());
        expected.sort_by(|a, b| (a.0.as_str(), a.1.as_str()).cmp(&(b.0.as_str(), b.1.as_str())));
        for incoming in [false, true] {
            let found = storage
                .edges_by_ids_at(&scope, &ids, incoming, &[], at)
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .expect("edges");
            let actual: Vec<_> = found
                .into_iter()
                .map(|edge| {
                    if incoming {
                        (edge.to, edge.from)
                    } else {
                        (edge.from, edge.to)
                    }
                })
                .collect();
            assert_eq!(actual, expected, "incoming={incoming}");
        }
    }

    #[tokio::test]
    async fn bulk_node_cursor_keeps_later_windows_of_the_same_identity() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let first = Snapshot::committed(1).expect("first");
        let second = Snapshot::committed(2).expect("second");
        let node = make_node(&artifact, "multi-window", first.value());
        let id = node.core.id.clone();
        apply(&storage, make_changeset(scope.clone(), vec![node])).await;
        apply(
            &storage,
            make_changeset(
                scope.clone(),
                vec![make_node(&artifact, "multi-window", second.value())],
            ),
        )
        .await;
        let mut read = node_keyset_read(
            &NodeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::AtOrAfter(first)),
                ..Default::default()
            },
            NODE_COLUMNS,
        );
        read.restrict_to_identities(std::slice::from_ref(&id));
        let (sql, params) = read
            .chunk_sql(
                Some(&[Value::Text(id.to_string()), Value::Integer(first.value())]),
                1,
            )
            .expect("chunk SQL");
        let rows = storage
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut cursor = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut rows = Vec::new();
                while let Some(row) = cursor.next()? {
                    rows.push(row_to_node(row)?);
                }
                Ok(rows)
            })
            .await
            .expect("next window");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].core.id, id);
        assert_eq!(rows[0].version.version_start, second);
    }

    /// SQLite reads a negative `LIMIT` as no limit, so a negative chunk would have no
    /// bound on its rows and no meaningful window of identities to bind.
    #[test]
    fn bulk_chunk_refuses_a_negative_limit() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("target").build();
        let read = bulk_edge_keyset_read(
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
        let bulk = BulkIdentities::new(0, 0, &[]);
        assert!(matches!(
            bulk.window(None, -1),
            Err(SqliteError::CorruptRow(_))
        ));
    }

    #[tokio::test]
    async fn compact_bulk_reads_keep_scope_pin_and_edge_kind() {
        use futures::TryStreamExt;

        let storage = store().await;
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
        assert_eq!(compact[0].version.version_start, at);
        assert_eq!(full[0].version.version_start, at);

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
        let storage = store().await;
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
                            version_start: at,
                            recipient: "old-reader".into()
                        },
                        hylla_storage::WorkReceiptRoute {
                            node_id: source_id.clone(),
                            version_start: later,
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
        let storage = store().await;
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
            version_start: at,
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
        let storage = store().await;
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
                version_start: at,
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
        let read = SqliteStorage::work_receipt_edge_read(&scope, &[id], &["reader".into()], at);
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
        let read = edge_keyset_read(&EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(target),
            snapshot: Some(SnapshotPredicate::At(Snapshot::committed(2).expect("pin"))),
            ..Default::default()
        });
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

    /// The VM steps of the statements a drain just issued, each run again on the
    /// same file, so a read through the stream's own window state is measured.
    async fn issued_vm_steps(storage: &SqliteStorage) -> i32 {
        let statements = take_issued_statements();
        let params = take_issued_params();
        assert_eq!(statements.len(), params.len());
        storage
            .conn
            .with_read(move |conn| {
                let mut steps = 0;
                for (sql, bound) in statements.iter().zip(&params) {
                    let mut statement = conn.prepare(sql)?;
                    let mut rows = statement.query(rusqlite::params_from_iter(bound.iter()))?;
                    while rows.next()?.is_some() {}
                    drop(rows);
                    steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                }
                Ok(steps)
            })
            .await
            .expect("replay")
    }

    /// A pinned outgoing drain with no kind filter seeks its sources, so it costs
    /// what its own edges cost, whatever else the scope holds, and returns each of
    /// them once. Red while every statement walked all the scope's edges through
    /// `idx_edges_opened` and sorted what it kept: a thread read's outgoing step
    /// then cost a million VM steps per chunk.
    #[tokio::test]
    async fn a_bulk_outgoing_drain_costs_its_own_edges_not_the_scope() {
        use futures::TryStreamExt;

        const SOURCES: usize = 4 * CHUNK;
        const NOISE: usize = 8 * SOURCES;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let id = |key: &str| NodeIdBuilder::new(&artifact).segment(key).build();
        let sources: Vec<NodeId> = (0..SOURCES)
            .map(|n| id(&format!("source-{n:05}")))
            .collect();
        let expected: std::collections::BTreeSet<(NodeId, NodeId)> = (0..SOURCES)
            .map(|n| {
                (
                    id(&format!("source-{n:05}")),
                    id(&format!("target-{:03}", n % 16)),
                )
            })
            .collect();

        let mut steps = Vec::new();
        for (label, noise) in [("alone", 0), ("among others", NOISE)] {
            let storage = store().await;
            let mut nodes = Vec::new();
            let mut edges = Vec::new();
            for n in 0..16 {
                nodes.push(make_node(&artifact, &format!("target-{n:03}"), at.value()));
            }
            for n in 0..SOURCES {
                let key = format!("source-{n:05}");
                nodes.push(make_node(&artifact, &key, at.value()));
                edges.push(edge_between(
                    &artifact,
                    &key,
                    &format!("target-{:03}", n % 16),
                    at.value(),
                ));
            }
            for n in 0..noise {
                let key = format!("noise-{n:05}");
                nodes.push(make_node(&artifact, &key, at.value()));
                edges.push(edge_between(
                    &artifact,
                    &key,
                    &format!("target-{:03}", n % 16),
                    at.value(),
                ));
            }
            let mut changes = make_changeset(scope.clone(), nodes);
            changes.edges = edges;
            storage.apply(changes).await.expect("fixture");

            let rows: Vec<Edge> = storage
                .edges_by_ids_at(&scope, &sources, false, &[], at)
                .try_collect()
                .await
                .expect(label);
            let read: std::collections::BTreeSet<(NodeId, NodeId)> = rows
                .iter()
                .map(|edge| (edge.from.clone(), edge.to.clone()))
                .collect();
            assert_eq!(rows.len(), SOURCES, "{label}: each edge once");
            assert_eq!(read, expected, "{label}: every edge out");

            let read = storage.edges_by_ids_at(&scope, &sources, false, &[], at);
            let (rows, _statements, cost, _ms) = issued_cost(&storage, read).await;
            assert_eq!(rows, SOURCES, "{label}: the measured drain's rows");
            steps.push(cost);
        }
        let (alone, among_others) = (steps[0], steps[1]);
        assert!(
            among_others <= 2 * alone,
            "{SOURCES} sources' edges cost {among_others} VM steps among {NOISE} others, \
             {alone} alone"
        );
    }

    /// A pinned incoming drain into one target with thousands of sources costs what
    /// the same edges cost spread over sixteen targets, and returns each edge once.
    /// Red while every chunk into one target read and sorted that target's whole
    /// group again: a card holding thirteen thousand comments cost thirty million
    /// VM steps to read its thread.
    #[tokio::test]
    async fn a_bulk_incoming_drain_into_one_busy_target_costs_what_a_spread_one_does() {
        use futures::TryStreamExt;

        const SOURCES: usize = 16 * CHUNK;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let id = |key: &str| NodeIdBuilder::new(&artifact).segment(key).build();

        let mut steps = Vec::new();
        for (label, targets) in [("spread over 16 targets", 16), ("into one busy target", 1)] {
            let storage = store().await;
            let mut nodes = Vec::new();
            let mut edges = Vec::new();
            let mut expected = std::collections::BTreeSet::new();
            for n in 0..targets {
                nodes.push(make_node(&artifact, &format!("target-{n:03}"), at.value()));
            }
            for n in 0..SOURCES {
                let key = format!("source-{n:05}");
                let target = format!("target-{:03}", n % targets);
                nodes.push(make_node(&artifact, &key, at.value()));
                edges.push(edge_between(&artifact, &key, &target, at.value()));
                expected.insert((id(&target), id(&key)));
            }
            let mut changes = make_changeset(scope.clone(), nodes);
            changes.edges = edges;
            storage.apply(changes).await.expect("fixture");
            let ids: Vec<NodeId> = (0..targets)
                .map(|n| id(&format!("target-{n:03}")))
                .collect();

            let rows: Vec<Edge> = storage
                .edges_by_ids_at(&scope, &ids, true, &[], at)
                .try_collect()
                .await
                .expect(label);
            let read: std::collections::BTreeSet<(NodeId, NodeId)> = rows
                .iter()
                .map(|edge| (edge.to.clone(), edge.from.clone()))
                .collect();
            assert_eq!(rows.len(), SOURCES, "{label}: each edge once");
            assert_eq!(read, expected, "{label}: every edge in");

            let read = storage.edges_by_ids_at(&scope, &ids, true, &[], at);
            let (rows, _statements, cost, _ms) = issued_cost(&storage, read).await;
            assert_eq!(rows, SOURCES, "{label}: the measured drain's rows");
            steps.push(cost);
        }
        let (spread, busy) = (steps[0], steps[1]);
        assert!(
            busy <= 2 * spread,
            "{SOURCES} edges into one target cost {busy} VM steps, {spread} over 16 targets"
        );
    }

    /// Every statement an incoming bulk read issues walks `idx_edges_into` in key
    /// order with no sort, and the two resumed within a busy target seek their
    /// cursor, rows sharing its `version_start` included, rather than reading the
    /// target's earlier rows again.
    #[tokio::test]
    async fn bulk_incoming_statements_seek_their_cursor_without_a_sort() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = NodeIdBuilder::new(&artifact).segment("target").build();
        let mut read = bulk_edge_keyset_read(
            &scope,
            std::slice::from_ref(&target),
            true,
            &["on".into(), "receipt_of".into()],
            Snapshot::committed(2).expect("pin"),
        );
        let cursor = [
            Value::Text(target.as_str().to_owned()),
            Value::Integer(Snapshot::committed(1).expect("start").value()),
            Value::Integer(7),
        ];
        let window = read.chunk_sql(None, 256).expect("window SQL");
        let bulk = read.bulk.as_mut().expect("a bulk read");
        assert_eq!(
            bulk.entering(),
            Within::Tied,
            "an incoming read splits ties"
        );
        bulk.within = Some(Within::Tied);
        let tied = read.chunk_sql(Some(&cursor), 256).expect("tied SQL");
        read.bulk.as_mut().expect("a bulk read").within = Some(Within::Past);
        let past = read.chunk_sql(Some(&cursor), 256).expect("past SQL");
        for (label, (sql, params), seek) in [
            ("window", window, "to_id=?"),
            (
                "within one version_start",
                tied,
                "to_id=? AND version_start=? AND rowid>?",
            ),
            (
                "past one version_start",
                past,
                "to_id=? AND version_start>?",
            ),
        ] {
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
                    .any(|step| step.contains("idx_edges_into") && step.contains(seek)),
                "{label}: must seek {seek} on idx_edges_into: {plan:?}"
            );
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{label}: must not sort: {plan:?}"
            );
        }
    }

    /// Drains `read` and says what its statements cost: rows, statements, the
    /// statements' VM steps replayed on the same file, and the live drain's ms.
    async fn issued_cost<T: 'static>(
        storage: &SqliteStorage,
        read: BoxStream<'static, Result<T, SqliteError>>,
    ) -> (usize, usize, i64, u128) {
        use futures::TryStreamExt;

        take_issued_statements();
        take_issued_params();
        let started = std::time::Instant::now();
        let rows: Vec<T> = read.try_collect().await.expect("read");
        let ms = started.elapsed().as_millis();
        let statements = ISSUED_STATEMENTS.with(|issued| issued.borrow().len());
        let steps = i64::from(issued_vm_steps(storage).await);
        (rows.len(), statements, steps, ms)
    }

    /// MEASURE, judging nothing: the storage calls one card's thread read makes on a
    /// store shaped like the work crate's big board, each with its statements and
    /// their VM steps, beside the two scope reads a whole head read makes. One card
    /// holds half the comments; each comment holds one or two receipts. The calls
    /// follow `support_head_with_receipts_at` for that card; the work crate's
    /// `thread_read_profile` records the real sequence on the real board, so the
    /// two agree on statements per call or this shape has drifted from it.
    #[tokio::test]
    #[ignore = "MEASURE: thread read statements and VM steps"]
    async fn thread_shaped_reads_vm_step_profile() {
        const CARDS: usize = 1_500;
        const COMMENTS: usize = 26_561;
        const BUSY_COMMENTS: usize = 13_281;
        const RECEIPTS: usize = 41_711;
        const BUSY_RECEIPTS: usize = 20_889;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let id = |key: &str| NodeIdBuilder::new(&artifact).segment(key).build();
        let edge = |from: &str, to: &str, kind: &str| {
            let mut edge = edge_between(&artifact, from, to, at.value());
            edge.relation_kind = Some(kind.into());
            edge
        };
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for card in 0..CARDS {
            nodes.push(make_node(&artifact, &format!("card-{card:04}"), at.value()));
        }
        for comment in 0..COMMENTS {
            let card = if comment < BUSY_COMMENTS {
                0
            } else {
                1 + comment % (CARDS - 1)
            };
            let key = format!("comment-{comment:05}");
            nodes.push(make_node(&artifact, &key, at.value()));
            edges.push(edge(&key, &format!("card-{card:04}"), "on"));
        }
        for receipt in 0..RECEIPTS {
            let comment = if receipt < BUSY_RECEIPTS {
                receipt % BUSY_COMMENTS
            } else {
                BUSY_COMMENTS + (receipt - BUSY_RECEIPTS) % (COMMENTS - BUSY_COMMENTS)
            };
            let key = format!("receipt-{receipt:05}");
            nodes.push(make_node(&artifact, &key, at.value()));
            edges.push(edge(&key, &format!("comment-{comment:05}"), "receipt_of"));
        }
        let mut changes = make_changeset(scope.clone(), nodes);
        changes.edges = edges;
        storage.apply(changes).await.expect("fixture");

        let card = vec![id("card-0000")];
        let comments: Vec<NodeId> = (0..BUSY_COMMENTS)
            .map(|n| id(&format!("comment-{n:05}")))
            .collect();
        let receipts: Vec<NodeId> = (0..BUSY_RECEIPTS)
            .map(|n| id(&format!("receipt-{n:05}")))
            .collect();
        let rendered: Vec<NodeId> = card
            .iter()
            .chain(&comments)
            .chain(&receipts)
            .cloned()
            .collect();
        let thread_kinds = ["on", "attached_to", "receipt_of"].map(String::from);
        let entry_kinds = ["attached_to", "receipt_of"].map(String::from);
        let pinned = Some(SnapshotPredicate::At(at));

        for run in 1..=2 {
            let mut thread = (0, 0, 0, 0);
            let mut report = |phase: &str, cost: (usize, usize, i64, u128), expected: usize| {
                let (rows, statements, steps, ms) = cost;
                eprintln!(
                    "thread_shaped_reads run={run} phase={phase} rows={rows} \
                     statements={statements} vm_steps={steps} ms={ms}"
                );
                assert_eq!(rows, expected, "{phase}: the shape's rows");
                if !phase.starts_with("head") {
                    thread.0 += rows;
                    thread.1 += statements;
                    thread.2 += steps;
                    thread.3 += ms;
                }
            };
            let cost = issued_cost(&storage, storage.nodes_by_ids_at(&scope, &card, at)).await;
            report("frontier1:nodes(card)", cost, 1);
            let read = storage.edges_by_ids_at(&scope, &card, true, &thread_kinds, at);
            report(
                "frontier1:in_thread(on,attached_to,receipt_of)",
                issued_cost(&storage, read).await,
                BUSY_COMMENTS,
            );
            let read = storage.nodes_by_ids_at(&scope, &comments, at);
            report(
                "frontier2:nodes(comments)",
                issued_cost(&storage, read).await,
                BUSY_COMMENTS,
            );
            let read = storage.edges_by_ids_at(&scope, &comments, true, &entry_kinds, at);
            report(
                "frontier2:others(attached_to,receipt_of)",
                issued_cost(&storage, read).await,
                BUSY_RECEIPTS,
            );
            let read = storage.nodes_by_ids_at(&scope, &receipts, at);
            report(
                "frontier3:nodes(receipts)",
                issued_cost(&storage, read).await,
                BUSY_RECEIPTS,
            );
            let read = storage.edges_by_ids_at(&scope, &receipts, true, &entry_kinds, at);
            report(
                "frontier3:others(attached_to,receipt_of)",
                issued_cost(&storage, read).await,
                0,
            );
            let read = storage.edges_by_ids_at(&scope, &rendered, false, &[], at);
            report(
                "support:outgoing",
                issued_cost(&storage, read).await,
                BUSY_COMMENTS + BUSY_RECEIPTS,
            );
            let read = storage.nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: pinned,
                ..Default::default()
            });
            report(
                "head:nodes",
                issued_cost(&storage, read).await,
                CARDS + COMMENTS + RECEIPTS,
            );
            let read = storage.edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: pinned,
                ..Default::default()
            });
            report(
                "head:edges",
                issued_cost(&storage, read).await,
                COMMENTS + RECEIPTS,
            );
            let (rows, statements, steps, ms) = thread;
            eprintln!(
                "thread_shaped_reads run={run} thread_total rows={rows} statements={statements} \
                 vm_steps={steps} ms={ms}"
            );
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

    /// A hand-driven drain's window step: a short chunk ends only the window it
    /// bound, and the drain ends once that window reached the last identity.
    fn finish_window(read: &mut KeysetRead, short: bool, window_end: Option<usize>) -> bool {
        if let Some((bulk, end)) = read.bulk.as_mut().zip(window_end) {
            if short {
                bulk.start = end;
            }
            short && end == bulk.ids.len()
        } else {
            short
        }
    }

    async fn bulk_publish_summary(storage: &SqliteStorage, prior: &Node, enrichment: &Enrichment) {
        let mut completed = prior.clone();
        completed.enrichment = Some(enrichment.clone());
        storage
            .apply_enrichment_submit(
                make_changeset(prior.core.scope.clone(), vec![completed]),
                hylla_storage::CasExpectation {
                    node_id: prior.core.id.clone(),
                    expected_version_start: prior.version.version_start,
                    intent: hylla_storage::CasIntent::EnrichmentSubmit {
                        expected_content_fingerprint: prior.core.content_fingerprint(),
                        expected_prior_enrichment: prior.enrichment.clone(),
                        children: Default::default(),
                    },
                },
                vec![0.8, 0.1, 0.2],
            )
            .await
            .expect("publish summary and vector");
    }

    async fn bulk_publish_candidate(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
        base: Option<Snapshot>,
        candidate: Snapshot,
        nodes: Vec<Node>,
        invalidations: Vec<hylla_storage::RetainedSummaryInvalidation>,
    ) {
        let digest = hylla_storage::IngestDigest::new(format!("{:064x}", candidate.value()))
            .expect("digest");
        storage
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                artifact: artifact.clone(),
                expected_base: base,
                expected_mutation_epoch: storage.artifact_mutation_epoch(artifact).await.unwrap(),
                candidate,
                publication_mapping: None,
                request_digest: digest.clone(),
                write_digest: digest.clone(),
                changes: make_changeset(Scope::Artifact(artifact.clone()), nodes),
                retained_nodes: Vec::new(),
                geometry_effects: Vec::new(),
                authoritative_outbound_sources: Vec::new(),
                retained_summary_invalidations: invalidations,
                embeddings: vec![],
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect("apply candidate");
        storage
            .finalize_ingest_candidate(hylla_storage::IngestFinalize {
                artifact: artifact.clone(),
                candidate,
                publication_mapping: None,
                request_digest: digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![1],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("finalize candidate");
    }

    async fn sparse_invalidation_bulk_node_drain(target: Option<usize>, other_scope: bool) {
        let storage = store().await;
        let artifact = if other_scope {
            ArtifactRef::new("fixture@partition", "main").unwrap()
        } else {
            artifact()
        };
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("pin");
        let ordinary = Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "ordinary summary".into(),
        };
        let historical = Enrichment {
            summary: "historical dependency context".into(),
            ..ordinary.clone()
        };
        let successor = Enrichment {
            summary: "replacement dependency context".into(),
            review_pass: historical.review_pass + 1,
            ..historical.clone()
        };
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let nodes: Vec<_> = (0..8192)
            .map(|n| {
                let mut node = make_node(&artifact, &format!("receipt-{n:05}"), at.value());
                node.core.content = Some(format!("receipt content {n}"));
                node.enrichment = None;
                node
            })
            .collect();
        let ids: Vec<_> = nodes.iter().map(|node| node.core.id.clone()).collect();
        let mut initial = nodes.clone();
        if target.is_none() {
            let mut unrelated = make_node(&artifact, "unrelated", at.value());
            unrelated.enrichment = None;
            initial.push(unrelated);
        }
        bulk_publish_candidate(&storage, &artifact, None, at, initial, vec![]).await;
        for node in &nodes {
            let enrichment =
                if !other_scope && target.is_some_and(|index| ids[index] == node.core.id) {
                    &historical
                } else {
                    &ordinary
                };
            bulk_publish_summary(&storage, node, enrichment).await;
        }
        let mutation_artifact = if other_scope {
            let foreign = ArtifactRef::new("fixture", "partition@main").unwrap();
            assert_ne!(foreign, artifact);
            assert_eq!(foreign.to_string(), artifact.to_string());
            foreign
        } else {
            artifact.clone()
        };
        let mut replaced = target.map_or_else(
            || make_node(&mutation_artifact, "unrelated", at.value()),
            |index| nodes[index].clone(),
        );
        replaced.core.scope = Scope::Artifact(mutation_artifact.clone());
        replaced.enrichment = None;
        if other_scope {
            let index = target.expect("foreign scope must share a requested identity");
            assert_eq!(replaced.core.id, ids[index]);
            assert_eq!(
                replaced.core.id,
                NodeIdBuilder::new(&mutation_artifact)
                    .segment(format!("receipt-{index:05}"))
                    .build()
            );
        }
        if other_scope || target.is_none() {
            if other_scope {
                bulk_publish_candidate(
                    &storage,
                    &mutation_artifact,
                    None,
                    at,
                    vec![replaced.clone()],
                    vec![],
                )
                .await;
            }
            bulk_publish_summary(&storage, &replaced, &historical).await;
        }
        replaced.enrichment = Some(historical.clone());
        let invalidated_at = Snapshot::committed(2).expect("invalidation");
        let windows = storage
            .node_windows(
                &Scope::Artifact(mutation_artifact.clone()),
                &replaced.core.id,
            )
            .await
            .expect("retained generation windows");
        let retained = windows
            .iter()
            .find(|window| window.end.is_none())
            .expect("the retained generation is open");
        bulk_publish_candidate(
            &storage,
            &mutation_artifact,
            Some(at),
            invalidated_at,
            vec![],
            vec![hylla_storage::RetainedSummaryInvalidation {
                node_id: replaced.core.id.clone(),
                expected_uuid: retained.uuid.clone(),
                expected_version_start: at,
                expected_content_fingerprint: replaced.core.content_fingerprint(),
            }],
        )
        .await;
        let selected_id = (!other_scope && target.is_some()).then(|| replaced.core.id.clone());
        let mut published = false;
        for (selected, publish) in [
            (invalidated_at, false),
            (at, true),
            (invalidated_at, false),
            (Snapshot::committed(3).unwrap(), false),
        ] {
            if publish {
                bulk_publish_summary(&storage, &replaced, &successor).await;
                published = true;
            }
            let expected_target = if selected.band() == 3 {
                successor.clone()
            } else {
                historical.clone()
            };
            let ordinary = ordinary.clone();
            let artifact = artifact.clone();
            let selected_id = selected_id.clone();
            let expected_ids: std::collections::BTreeSet<_> = ids.iter().cloned().collect();
            let scope_for_read = scope.clone();
            let ids_for_read = ids.clone();
            let (actual_ids, steps) = storage
                .conn
                .with_read(move |conn| {
                    let mut read = node_keyset_read(
                        &NodeQuery {
                            scope: Some(scope_for_read.clone()),
                            snapshot: Some(SnapshotPredicate::At(selected)),
                            ..Default::default()
                        },
                        NODE_COLUMNS,
                    );
                    read.restrict_to_identities(&ids_for_read);
                    let mut after = None;
                    let mut actual_ids = std::collections::BTreeSet::new();
                    let mut steps = 0;
                    loop {
                        let window_end = read
                            .bulk
                            .as_ref()
                            .map(|bulk| bulk.window(after.as_deref(), 256))
                            .transpose()?
                            .map(|window| window.end);
                        let (sql, params) = read.chunk_sql(after.as_deref(), 256)?;
                        let mut statement = conn.prepare(&sql)?;
                        let key_start = statement.column_count() - read.keys.len();
                        let mut rows =
                            statement.query(rusqlite::params_from_iter(params.iter()))?;
                        let mut chunk = 0;
                        while let Some(row) = rows.next()? {
                            let node = row_to_node(row)?;
                            let matching = selected_id.as_ref() == Some(&node.core.id);
                            let expected = if matching {
                                &expected_target
                            } else {
                                &ordinary
                            };
                            assert_eq!(node.core.scope, Scope::Artifact(artifact.clone()));
                            assert_eq!(
                                node.enrichment.as_ref(),
                                Some(expected),
                                "{}",
                                node.core.id
                            );
                            let replacement_selected = matching && selected.band() == 3;
                            assert_eq!(
                                node.version.version_start,
                                if replacement_selected { selected } else { at }
                            );
                            assert_eq!(
                                node.version.version_end,
                                if matching && published && !replacement_selected {
                                    Some(Snapshot::committed(3).unwrap())
                                } else {
                                    None
                                }
                            );
                            assert!(actual_ids.insert(node.core.id), "duplicate node");
                            after = Some(vec![row.get::<_, Value>(key_start)?]);
                            chunk += 1;
                        }
                        drop(rows);
                        steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                        if finish_window(&mut read, chunk < 256, window_end) {
                            break;
                        }
                    }
                    Ok((actual_ids, steps))
                })
                .await
                .expect("drain");
            assert_eq!(actual_ids, expected_ids);
            assert!(
                steps < 1_000_000,
                "sparse invalidation bulk node drain used {steps} VM steps at {selected:?}"
            );
        }
    }

    #[tokio::test]
    async fn bulk_node_drain_with_one_unrelated_invalidation() {
        sparse_invalidation_bulk_node_drain(None, false).await;
    }

    #[tokio::test]
    async fn bulk_node_drain_restores_one_matching_historical_summary() {
        sparse_invalidation_bulk_node_drain(Some(4096), false).await;
    }

    #[tokio::test]
    async fn bulk_node_drain_same_id_in_another_scope_does_not_leak_summary() {
        sparse_invalidation_bulk_node_drain(Some(4096), true).await;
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
            !plan
                .iter()
                .any(|step| step.starts_with("SCAN ") && step != "SCAN CONSTANT ROW"),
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

    /// A file holding what a planner weighs: cards, closed versions, threads and
    /// receipts. Stats change a plan only after `ANALYZE`, so a test of a plan runs on
    /// this file with and without them.
    async fn populated_facts_store(analyzed: bool) -> SqliteStorage {
        let storage = store().await;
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
                "INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                 SELECT {scoped},{from},{to},'depends_on','{relation}','fixture',1,'EXTRACTED',1000000 FROM {table};"
            )
        };
        let node = |id: &str, kind: &str, start: &str, end: &str, content: &str, table: &str| {
            format!(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                 SELECT {scoped},{id},'{kind}','n',{start},{end},{content} FROM {table};"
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
            node(&comment_id, "work.comment", "1000000", "NULL", "'{}'", "cards, items"),
            edge(&comment_id, &card_id, "on", "cards, items"),
            node(&question_id, "work.question", "1000000", "NULL", "'{}'", "cards"),
            edge(&question_id, &card_id, "on", "cards"),
            node(&answer_id, "work.answer", "1000000", "NULL", "'{}'", "cards"),
            edge(&answer_id, &question_id, "answers", "cards"),
            node(&item_id, "work.receipt", "1000000", "NULL", "'{}'", "cards, items, receipts"),
            edge(&item_id, &comment_id, "receipt_of", "cards, items, receipts"),
            node(&card_receipt_id, "work.receipt", "1000000", "NULL", "'{}'", "cards, card_receipts"),
            edge(&card_receipt_id, &card_id, "receipt_of", "cards, card_receipts"),
            format!(
                "INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end)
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
             DROP TABLE archived; DROP TABLE moved; DROP TABLE card_receipts; DROP TABLE closed_edges;"
                .to_owned(),
        ]
        .join("\n")
    }

    /// Every step of every facts read, on the pins a real read takes, with and without
    /// stats: a plan that is wrong on a file a read meets is wrong. A plan cannot see an
    /// index of the wrong shape, which `a_column_reads_cost_does_not_grow_with_history`
    /// sees.
    #[tokio::test]
    async fn card_facts_statements_seek_every_step_and_hold_no_temp_object() {
        let scope = Scope::Artifact(artifact());
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            for at in [
                Snapshot::committed(2).expect("pin"),
                Snapshot::working(2, 1).expect("pin"),
            ] {
                for (driver, bound) in [
                    (CardFactsDriver::OneId, "a-card"),
                    (CardFactsDriver::OneColumn, "a-column"),
                ] {
                    let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
                        &scope, at, true, driver,
                    );
                    params.push(Value::Text(bound.to_owned()));
                    let plan = plan_of(&storage, sql, params).await;
                    let what = format!("{bound} at {at:?} analyzed={analyzed}");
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
            let (sql, mut params) =
                SqliteStorage::work_card_facts_query_with_metadata(&scope, at, false, driver);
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

    /// Every relation of the files read is a seek on its own index, on the pins a poll
    /// takes, with and without stats, and the statement holds no temp object. A file
    /// with no work schema has no such index and still builds none.
    #[tokio::test]
    async fn cards_files_statement_seeks_every_step_and_holds_no_temp_object() {
        let scope = Scope::Artifact(artifact());
        let card = || std::iter::repeat_n(Value::Text("a-card".into()), FILES_CARD_BINDS);
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            for at in [
                Snapshot::committed(2).expect("pin"),
                Snapshot::working(2, 1).expect("pin"),
            ] {
                let (sql, mut params) = SqliteStorage::work_cards_files_query(&scope, at, true);
                params.extend(card());
                // A SELECT of scalar subqueries reads its one result row from no table;
                // SQLite names that "SCAN CONSTANT ROW". It reads nothing the board holds,
                // so it is the one scan this statement may show.
                let plan: Vec<String> = plan_of(&storage, sql, params)
                    .await
                    .into_iter()
                    .filter(|step| step != "SCAN CONSTANT ROW")
                    .collect();
                let what = format!("files at {at:?} analyzed={analyzed}");
                assert_no_whole_table_or_temp_object(&plan, &what);
                for index in [
                    "idx_work_on_into",
                    "idx_work_answers_into",
                    "idx_work_attached_into",
                ] {
                    assert_plan_holds(&plan, &[index, "to_id=? AND <expr>>?"], &what);
                }
                // One step seeking by its target is not enough: each relation appears in
                // more than one subquery, and a subquery that lost its target seek walks
                // every such edge on the board, once per card on every poll.
                for step in plan
                    .iter()
                    .filter(|step| step.contains("idx_work_") && step.contains("_into"))
                {
                    assert!(
                        step.contains("to_id=?"),
                        "a step of {what} does not seek its target: {step}: {plan:?}"
                    );
                }
            }
        }
        let storage = store().await;
        let (sql, mut params) = SqliteStorage::work_cards_files_query(
            &scope,
            Snapshot::committed(2).expect("pin"),
            false,
        );
        params.extend(card());
        let plan = plan_of(&storage, sql, params).await;
        for temp in ["MATERIALIZE", "AUTOMATIC", "TEMP B-TREE", "CO-ROUTINE"] {
            assert!(
                !plan.iter().any(|step| step.contains(temp)),
                "{temp} with no work schema: {plan:?}"
            );
        }
        assert_plan_holds(&plan, &["idx_edges_into", "to_id=?"], "no work schema");
    }

    /// A card's file activity is the newest file hung on the card, on an item on it or on
    /// an answer to one, open at the pin, and never another card's. A read receipt, on
    /// the card, an item or an answer, never counts: reading a card does not touch it.
    /// Each requested card gets one entry in request order, a missing one `None`, with
    /// and without the work schema.
    #[tokio::test]
    async fn cards_files_latest_follows_files_on_the_card_its_items_and_answers_and_never_receipts()
    {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("pin");
        for work_schema in [false, true] {
            let storage = store().await;
            if work_schema {
                storage
                    .ensure_work_receipt_schema()
                    .await
                    .expect("work schema");
            }
            let card = fact_card(&artifact, "sat-card", at(1).value(), r#"{"column":"todo"}"#);
            let card_id = card.core.id.clone();
            let other = fact_card(
                &artifact,
                "sat-other",
                at(1).value(),
                r#"{"column":"todo"}"#,
            );
            let other_id = other.core.id.clone();
            apply(&storage, make_changeset(scope.clone(), vec![card, other])).await;
            for (pin, name, kind, to, relation_kind) in [
                (2, "sat-question", "work.question", "sat-card", "on"),
                (3, "sat-answer", "work.answer", "sat-question", "answers"),
                (4, "sat-file", "work.attachment", "sat-card", "attached_to"),
                (
                    5,
                    "sat-receipt-question",
                    "work.receipt",
                    "sat-question",
                    "receipt_of",
                ),
                (
                    6,
                    "sat-receipt-answer",
                    "work.receipt",
                    "sat-answer",
                    "receipt_of",
                ),
                (
                    7,
                    "sat-file-answer",
                    "work.attachment",
                    "sat-answer",
                    "attached_to",
                ),
                (
                    8,
                    "sat-receipt-other",
                    "work.receipt",
                    "sat-other",
                    "receipt_of",
                ),
                (
                    9,
                    "sat-receipt-card",
                    "work.receipt",
                    "sat-card",
                    "receipt_of",
                ),
            ] {
                let mut changes = make_changeset(
                    scope.clone(),
                    vec![thread_row(&artifact, name, kind, at(pin).value())],
                );
                changes.edges.push(relation(
                    &artifact,
                    name,
                    to,
                    relation_kind,
                    at(pin).value(),
                ));
                apply(&storage, changes).await;
            }
            let missing = NodeIdBuilder::new(&artifact).segment("sat-missing").build();
            let asked = [card_id.clone(), missing.clone(), other_id.clone()];
            // Pins 5, 6, 8 and 9 each open a receipt edge; none moves either card.
            for (pin, on_card, on_other) in [
                (1, None, None),
                (3, None, None),
                (4, Some(4), None),
                (5, Some(4), None),
                (6, Some(4), None),
                (7, Some(7), None),
                (8, Some(7), None),
                (9, Some(7), None),
            ] {
                let latest = storage
                    .work_cards_files_latest(&scope, &asked, at(pin))
                    .await
                    .expect("files");
                assert_eq!(
                    latest,
                    vec![
                        (card_id.clone(), on_card.map(at)),
                        (missing.clone(), None),
                        (other_id.clone(), on_other.map(at)),
                    ],
                    "pin {pin} work_schema={work_schema}"
                );
            }
            assert!(
                storage
                    .work_cards_files_latest(&scope, &[], at(9))
                    .await
                    .expect("no cards")
                    .is_empty()
            );
        }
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
            let read = SqliteStorage::work_pending_request_read(scope.clone(), at, true);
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
                let storage = store().await;
                storage
                    .ensure_work_receipt_schema()
                    .await
                    .expect("work schema");
                storage
                    .conn
                    .execute_batch(&format!(
                        "WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<{questions})
                         INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                         SELECT {scoped},'{root}/question/asked-'||n,'work.question','n',1000000,'{{}}' FROM seq WHERE n<{questions};
                         WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<{questions})
                         INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                         SELECT {scoped},'{root}/answer/'||n,'{root}/question/asked-'||n,'depends_on','answers','fixture',1,'EXTRACTED',1000000 FROM seq WHERE n<{questions};
                         INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content) VALUES
                         ({scoped},'{root}/question/request-open','work.question','n',1000000,'{{\"settings_approval\":{{\"state\":\"request\"}}}}'),
                         ({scoped},'{root}/question/request-torn','work.question','n',1000000,'{{');"
                    ))
                    .await
                    .expect("owned fixture");
                storage
            }
        };
        let read = |storage: &SqliteStorage| {
            let (sql, params) = SqliteStorage::work_pending_request_read(scope.clone(), at, true)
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
            let (sql, mut params) =
                SqliteStorage::work_card_facts_query_with_metadata(&scope, at, true, driver);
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
            let storage = store().await;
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

    /// The place statement on the pins a real read takes, with and without stats. It
    /// seeks every step as the facts statement does, and no step goes near a thread.
    #[tokio::test]
    async fn the_place_statement_seeks_every_step_and_reads_no_thread() {
        let scope = Scope::Artifact(artifact());
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            for at in [
                Snapshot::committed(2).expect("pin"),
                Snapshot::working(2, 1).expect("pin"),
            ] {
                let (sql, mut params) = SqliteStorage::work_card_places_query_with_metadata(
                    &scope,
                    at,
                    true,
                    CardFactsDriver::OneId,
                );
                params.push(Value::Text("a-card".to_owned()));
                let plan = plan_of(&storage, sql, params).await;
                let what = format!("places at {at:?} analyzed={analyzed}");
                assert_no_whole_table_or_temp_object(&plan, &what);
                assert_plan_holds(&plan, &["SEARCH first", "node_id=?"], &what);
                assert_plan_holds(&plan, &["SEARCH edges", "from_id=?"], &what);
                assert_plan_holds(
                    &plan,
                    &["idx_work_card_live", "node_id=? AND <expr>>?"],
                    &what,
                );
                for thread in [
                    "idx_work_on_into",
                    "idx_work_answers_into",
                    "idx_edges_into",
                ] {
                    assert!(
                        !plan.iter().any(|step| step.contains(thread)),
                        "{thread} in {what}: {plan:?}"
                    );
                }
            }
        }
    }

    /// One read of every card as a whole listing takes it: the rows and the VM steps of
    /// one statement per card. The walk that finds their ids seeks on the primary key
    /// inside the cards' own id range, which
    /// `the_named_reads_side_reads_seek_what_they_name` holds, so no comment id is in it.
    async fn every_card_vm_steps(storage: &SqliteStorage, query: CardRowsQuery) -> (usize, i64) {
        let scope = Scope::Artifact(artifact());
        let at = Snapshot::committed(100).expect("pin");
        let start = format!("{}/card/", artifact());
        let metadata = storage
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire);
        storage
            .conn
            .with_read(move |conn| {
                let driver = CardFactsDriver::OneId;
                let (sql, params) = query(&scope, at, metadata, driver);
                let mut rows = Vec::new();
                let mut steps = 0_i64;
                let diagnostics = crate::read_diagnostics::ReadDiagnostics::default();
                for id in node_ids_starting(conn, &scope, &start, &diagnostics)? {
                    // A new statement each time: this counter is the statement's own,
                    // and reusing one would count the cards before it again.
                    let mut statement = conn.prepare(&sql)?;
                    push_card_facts(&mut statement, &params, driver, id, &mut rows)?;
                    steps += i64::from(statement.get_status(rusqlite::StatementStatus::VmStep));
                }
                Ok((rows.len(), steps))
            })
            .await
            .expect("the measured read")
    }

    /// 100 comments more on each of the 100 cards `seed_facts_sql` files: 10,000 more
    /// rows and 10,000 more edges, and no card.
    fn more_comments_sql() -> String {
        let artifact = artifact();
        let root = artifact.to_string();
        let scoped = format!(
            "'artifact','{}','{}'",
            artifact.artifact_id, artifact.branch
        );
        format!(
            "CREATE TEMP TABLE more_cards(c INTEGER PRIMARY KEY);
             CREATE TEMP TABLE more(m INTEGER PRIMARY KEY);
             WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<99) INSERT INTO more_cards SELECT n FROM seq;
             WITH RECURSIVE seq(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM seq WHERE n<99) INSERT INTO more SELECT n FROM seq;
             INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
             SELECT {scoped},'{root}/comment/more-'||c||'-'||m,'work.comment','n',1000000,NULL,'{{}}' FROM more_cards, more;
             INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
             SELECT {scoped},'{root}/comment/more-'||c||'-'||m,'{root}/card/open-'||c,'depends_on','on','fixture',1,'EXTRACTED',1000000 FROM more_cards, more;
             DROP TABLE more_cards; DROP TABLE more;"
        )
    }

    /// A plan cannot see what a statement walks, so the statement's own counter does.
    /// Comments added to the board, the cards held fixed: the place list's VM steps stay
    /// where they were, with and without stats, and the facts read's grow. The facts read
    /// is the control: if it did not grow, the flat count would prove nothing.
    #[tokio::test]
    async fn the_place_lists_cost_does_not_grow_with_comments() {
        let filed = |more: bool| async move {
            let storage = store().await;
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let more = if more {
                more_comments_sql()
            } else {
                String::new()
            };
            storage
                .conn
                .execute_batch(&format!(
                    "{}\n{more}",
                    seed_facts_sql(&FactsScene::default())
                ))
                .await
                .expect("owned fixture");
            storage
        };
        let few = filed(false).await;
        let many = filed(true).await;
        for stats in [false, true] {
            if stats {
                few.conn.execute_batch("ANALYZE;").await.expect("stats");
                many.conn.execute_batch("ANALYZE;").await.expect("stats");
            }
            let places = SqliteStorage::work_card_places_query_with_metadata;
            let facts = SqliteStorage::work_card_facts_query_with_metadata;
            let (cards, base) = every_card_vm_steps(&few, places).await;
            let (grown_cards, measured) = every_card_vm_steps(&many, places).await;
            let (_, facts_base) = every_card_vm_steps(&few, facts).await;
            let (_, facts_measured) = every_card_vm_steps(&many, facts).await;
            eprintln!(
                "LISTING_PLACES vm_steps stats={stats} cards={cards} base={base} \
                 comments_10000_more={measured} facts_base={facts_base} \
                 facts_comments_10000_more={facts_measured}"
            );
            assert_eq!((cards, grown_cards), (100, 100), "the cards it reads");
            assert!(
                measured.abs_diff(base) <= (base / 32).unsigned_abs(),
                "stats={stats}: {measured} VM steps against {base} with no more comments"
            );
            assert!(
                facts_measured > facts_base * 2,
                "stats={stats}: the control did not grow: {facts_measured} against {facts_base}"
            );
        }
    }

    /// What a page returns: the place list says what the facts read says of every card it
    /// selects, at a pin, by each selection. Each kind of card a listing holds is here, so
    /// no position can shift between the two reads. The values are held too, because
    /// the two share a statement and would agree on any fault in it.
    #[tokio::test]
    async fn the_place_list_says_what_the_facts_read_says_at_every_pin() {
        use hylla_storage::WorkCardSelection::{Columns, Ids, IdsStarting};
        use hylla_storage::{WorkCardFacts, WorkCardPlace};
        for schema in [false, true] {
            let storage = store().await;
            if schema {
                storage
                    .ensure_work_receipt_schema()
                    .await
                    .expect("work schema");
            }
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            let at = |n: i64| Snapshot::committed(n).expect("pin");
            let card =
                |name: &str, content: &str| fact_card(&artifact, name, at(1).value(), content);
            let todo = r#"{"column":"todo"}"#;
            let moved = card("moved", todo);
            let archived = card("archived", todo);
            let deleted = card("deleted", todo);
            let step_card = card("step", r#"{"body":"running"}"#);
            let mut run = make_node(&artifact, "run", at(1).value());
            run.core.kind = "work.run".into();
            let ids = [
                moved.core.id.clone(),
                archived.core.id.clone(),
                deleted.core.id.clone(),
                step_card.core.id.clone(),
            ];
            let mut filed = make_changeset(
                scope.clone(),
                vec![
                    moved.clone(),
                    archived.clone(),
                    deleted.clone(),
                    step_card,
                    run,
                ],
            );
            filed
                .edges
                .push(relation(&artifact, "step", "run", "step_of", at(1).value()));
            apply(&storage, filed).await;

            let mut moved_on = moved;
            moved_on.version = SnapshotWindow::open(at(2));
            moved_on.core.content = Some(r#"{"column":"doing"}"#.to_owned());
            let mut archived_on = archived;
            archived_on.version = SnapshotWindow::open(at(2));
            archived_on.core.content = Some(r#"{"column":"todo","archived":true}"#.to_owned());
            apply(
                &storage,
                make_changeset(scope.clone(), vec![moved_on, archived_on]),
            )
            .await;
            let mut gone = deleted;
            gone.version = gone.version.close(at(3)).expect("close");
            apply(&storage, make_changeset(scope.clone(), vec![gone])).await;

            let selections = [
                ("every id", IdsStarting(String::new())),
                ("named", Ids(ids.to_vec())),
                ("a column", Columns(vec!["todo".to_owned()])),
            ];
            for pin in [1, 2, 3, 4] {
                for (what, selection) in &selections {
                    let facts: Vec<WorkCardFacts> = storage
                        .work_card_facts_of(&scope, selection, at(pin))
                        .await
                        .expect("the facts read");
                    let places = storage
                        .work_card_places_of(&scope, selection, at(pin))
                        .await
                        .expect("the place list");
                    let expected: Vec<WorkCardPlace> = facts
                        .into_iter()
                        .map(|fact| WorkCardPlace {
                            id: fact.id,
                            key: fact.key,
                            column: fact.column,
                            step_column: fact.step_column,
                            archived: fact.archived,
                        })
                        .collect();
                    assert_eq!(places, expected, "{what} at pin {pin} schema={schema}");
                }
                let places = storage
                    .work_card_places_of(&scope, &Ids(ids.to_vec()), at(pin))
                    .await
                    .expect("the place list");
                let held: Vec<(&str, Option<&str>, Option<&str>, bool)> = places
                    .iter()
                    .map(|place| {
                        (
                            place.key.as_str(),
                            place.column.as_deref(),
                            place.step_column.as_deref(),
                            place.archived,
                        )
                    })
                    .collect();
                let moved_in = if pin == 1 { "todo" } else { "doing" };
                let mut want = vec![("moved", Some(moved_in), None, false)];
                want.push(("archived", Some("todo"), None, pin > 1));
                if pin < 3 {
                    want.push(("deleted", Some("todo"), None, false));
                }
                want.push(("step", None, Some("running"), false));
                want.sort_by_key(|row| row.0);
                let mut sorted = held;
                sorted.sort_by_key(|row| row.0);
                assert_eq!(sorted, want, "pin {pin} schema={schema}");
            }
        }
    }

    /// A thread no read can finish is the facts read's refusal. The place list reads past
    /// it, which also tells the two statements apart on the adapter's own route.
    #[tokio::test]
    async fn the_place_list_reads_past_a_thread_the_facts_read_refuses() {
        use hylla_storage::WorkCardSelection::Ids;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let held = fact_card(&artifact, "held", 1, r#"{"column":"todo"}"#);
        let note = thread_row(&artifact, "note", "work.comment", 1);
        let note_id = note.core.id.to_string();
        let selection = Ids(vec![held.core.id.clone()]);
        let mut filed = make_changeset(scope.clone(), vec![held, note]);
        filed
            .edges
            .push(relation(&artifact, "note", "held", "on", 1));
        apply(&storage, filed).await;
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute("DELETE FROM nodes WHERE node_id = ?1", [&note_id])?;
                Ok(())
            })
            .await
            .expect("owned damage");

        let refused = storage
            .work_card_facts_of(&scope, &selection, Snapshot::new(1))
            .await;
        assert!(
            matches!(refused, Err(SqliteError::WorkNodeCorrupt { .. })),
            "{refused:?}"
        );
        let places = storage
            .work_card_places_of(&scope, &selection, Snapshot::new(1))
            .await
            .expect("the place list");
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].column.as_deref(), Some("todo"));
    }

    /// An index holds no bound value, so the end key's scale is a literal in its text.
    #[test]
    fn the_live_end_keys_scale_is_the_snapshot_scale() {
        assert!(
            WORK_LIVE_END.contains(&format!("version_end % {} <> 0", Snapshot::SCALE)),
            "{WORK_LIVE_END}"
        );
    }

    /// A column's read seeks on where a card sits and on its end, each of which a pin
    /// sees differently. The seek must find what the whole statement's window finds.
    #[tokio::test]
    async fn a_column_read_at_each_pin_finds_what_an_id_read_at_that_pin_finds() {
        use hylla_storage::WorkCardSelection::{Columns, Ids};
        let storage = store().await;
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
                    "UPDATE nodes SET version_end = ?1 WHERE node_id = ?2",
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
                        version_start: at,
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
            let storage = store().await;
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
        let storage = store().await;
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
    }

    /// A run's card sits in the column its raw body names. A compact row that lost the
    /// body would return it from that column's read as a card in no column, and a move
    /// would write the column's order without it.
    #[tokio::test]
    async fn a_columns_read_refuses_a_run_cards_compact_row_with_no_place() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = store().await;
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
    }

    /// A column-less card whose body happens to name a column is not in it, so a bad
    /// flag on it stops no read of that column. The same body under an open step puts
    /// the card there, and then the flag is the column's to refuse.
    #[tokio::test]
    async fn a_column_less_card_with_no_open_step_is_in_no_column() {
        use hylla_storage::WorkCardSelection::Columns;
        let storage = store().await;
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
    }

    /// Two windows of one card open at one pin: which holds the truth is unknowable, so
    /// no read picks one, including the read of a column that holds only one of them. A
    /// closed version between the two hides nothing. Naming one card twice reads one row
    /// twice, which is no damage.
    #[tokio::test]
    async fn a_card_with_two_windows_open_at_the_pin_is_refused_by_every_read() {
        use hylla_storage::WorkCardSelection::{Columns, Ids, IdsStarting};
        for (doubled_in, closed_between) in [("todo", false), ("other", false), ("other", true)] {
            let storage = store().await;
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
                        "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                         SELECT scope_kind,artifact_id,branch,node_id,kind,name,?2,?3,?4 FROM nodes WHERE node_id = ?1 AND version_start = ?5";
                    let first = committed(1);
                    if let Some(closed_to) = closed_to {
                        conn.execute(
                            double,
                            (&owned, closed_from, Some(closed_to), "{\"column\":\"gone\"}", first),
                        )?;
                    }
                    conn.execute(double, (&owned, open_from, None::<i64>, &content, first))?;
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
        let storage = store().await;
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
            let storage = store().await;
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
        }
    }

    /// A selection reads its cards and no others: a bad row outside it costs nothing
    /// and fails nothing, and the same row inside it is named.
    #[tokio::test]
    async fn a_card_selection_fails_on_the_rows_it_read_and_no_others() {
        use hylla_storage::WorkCardSelection::{Columns, Ids, IdsStarting};
        let storage = store().await;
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
        let storage = store().await;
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
                 DROP INDEX idx_work_attached_into;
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
            ("idx_work_attached_into", true),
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
        let storage = store().await;
        let scope = Scope::Artifact(ArtifactRef::new("history-board", "main").expect("scope"));
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                 VALUES ('artifact','history-board','main','history-board@main/card','work.card','card',1000000,'{\"column\":\"backlog\"}');
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<1000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                 SELECT 'artifact','history-board','main','question-'||n,'work.question','q',1000000,'{}' FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<1000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                 SELECT 'artifact','history-board','main','answer-'||n,'work.answer','a',1000000,'{}' FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<54000)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                 SELECT 'artifact','history-board','main','noise-'||n,CASE WHEN n<=25000 THEN 'work.receipt' ELSE 'work.notice' END,'noise',1000000,'{}' FROM seq;
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                 SELECT scope_kind,artifact_id,branch,node_id,kind,name,0,1000000,content FROM nodes;
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                 SELECT scope_kind,artifact_id,branch,node_id,'history-board@main/card','depends_on','on','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.question' AND version_end IS NULL;
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                 SELECT scope_kind,artifact_id,branch,node_id,replace(node_id,'answer-','question-'),'depends_on','answers','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.answer' AND version_end IS NULL;
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start)
                 SELECT scope_kind,artifact_id,branch,node_id,'history-board@main/card','depends_on','receipt_of','fixture',1,'extracted',1000000 FROM nodes WHERE kind='work.receipt' AND version_end IS NULL;
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end)
                 SELECT scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,0,1000000 FROM edges;"
            )?;
            Ok(())
        }).await.expect("owned history fixture");
        let at = Snapshot::committed(1).expect("pin");
        let (sql, mut params) = SqliteStorage::work_card_facts_query_with_metadata(
            &scope,
            at,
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
        let storage = store().await;
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 SELECT 'artifact', 'history', 'main', 'n-' || n, 'work.comment', 'n', n * 1000000 FROM seq;
                 WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, algo_provenance,
                     confidence, confidence_tier, version_start)
                 SELECT 'artifact', 'history', 'main', 'n-' || n, 'root', 'depends_on', 'test', 1, 'extracted', n * 1000000 FROM seq;"
            )?;
            let scope = Scope::Artifact(ArtifactRef::new("history", "main").expect("scope"));
            for pred in [SnapshotPredicate::After(Snapshot::new(69999000000)), SnapshotPredicate::ClosedAfter(Snapshot::new(69999000000))] {
                for (table, read) in [
                    ("nodes", node_keyset_read(&NodeQuery { scope: Some(scope.clone()), snapshot: Some(pred), ..NodeQuery::default() }, NODE_COLUMNS)),
                    ("edges", edge_keyset_read(&EdgeQuery { scope: Some(scope.clone()), snapshot: Some(pred), ..EdgeQuery::default() })),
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
        let storage = store().await;
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < 70000)
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 SELECT 'artifact', 'history', 'main', 'history@main/comment/' || n, 'work.comment', 'n', n * 1000000 FROM seq;
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 VALUES ('artifact', 'history', 'main', 'history@main/assignment/one', 'work.assignment', 'n', 1000000);"
            )?;
            let scope = Scope::Artifact(ArtifactRef::new("history", "main").expect("scope"));
            let (sql, params) = id_prefix_read(&scope, "history@main/assignment/").chunk_sql(None, 1024)?;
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
                     (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end)
                     SELECT 'artifact', 'history', 'main', 'n', 'code.Function', 'n', n, 10000+n FROM seq;
                     WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n < {count})
                     INSERT OR IGNORE INTO edges
                     (scope_kind, artifact_id, branch, from_id, to_id, edge_family, algo_provenance,
                      confidence, confidence_tier, version_start, version_end)
                     SELECT 'artifact', 'history', 'main', 'a', 'b', 'depends_on', 'test', 1, 'extracted', n, 20000+n FROM seq;"
                ))?;
                let measured = measure(conn)?;
                assert_eq!(measured[0].0, 10000 + count);
                assert_eq!(measured[1].0, 20000 + count);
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
                assert_eq!(scope_high_water(conn, kind, id, branch, None)?, Snapshot::new(0));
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
        let id_read = node_keyset_read(&q, NODE_ID_COLUMN);
        let row_read = node_keyset_read(&q, NODE_COLUMNS);
        // Published rows hide candidate closes while recovery remains Applied.
        // Keep this oracle independent of the production projection transformer.
        let allowed_row_projection = NODE_COLUMNS.replace(
            "version_start, version_end,",
            "version_start, CASE WHEN EXISTS (SELECT 1 FROM ingest_checkpoints pending WHERE nodes.scope_kind = 'artifact' AND pending.artifact_id = nodes.artifact_id AND pending.branch = nodes.branch AND pending.state = 'applied' AND pending.candidate_snapshot = nodes.version_end) THEN NULL ELSE version_end END AS version_end,",
        );
        let keys = id_read.keys.join(", ");
        let resumed = [Value::Text("some/node".into())];

        for after in [None, Some(&resumed[..])] {
            let (id_sql, id_params) = id_read.chunk_sql(after, 5).expect("identity SQL");
            let (row_sql, row_params) = row_read.chunk_sql(after, 5).expect("row SQL");

            let id_tail = id_sql
                .strip_prefix(&format!("SELECT {NODE_ID_COLUMN}, {keys} FROM nodes"))
                .expect("the id read selects the id column and its keys, nothing else");
            let row_tail = row_sql
                .strip_prefix(&format!(
                    "SELECT {allowed_row_projection}, {keys} FROM nodes"
                ))
                .expect("the row read selects the immutable version row at the requested snapshot");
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
    /// `true` was invisible (SPEC §1.1.17 queryable-reject flag would silently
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

    /// A node's split label (DL-386 item 2) round-trips through apply and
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

    #[tokio::test]
    async fn own_content_fingerprint_round_trips_known_and_unknown_exact_rows() {
        let storage = store().await;
        let artifact = artifact();
        let unknown = make_node(&artifact, "unknown-own-content", 1);
        let mut known = make_node(&artifact, "known-own-content", 1);
        known.core.own_content_fingerprint = Some(
            hylla_model::OwnContentFingerprint::from_unit_bytes(b"exact owned bytes"),
        );
        apply(
            &storage,
            make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![unknown.clone(), known.clone()],
            ),
        )
        .await;
        for expected in [&unknown, &known] {
            let actual = storage
                .get_node(&expected.core.scope, &expected.core.id)
                .await
                .expect("hydrate exact node row");
            assert_eq!(&actual, expected);
        }
        let rows: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("hydrate streamed row"))
            .collect()
            .await;
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&unknown));
        assert!(rows.contains(&known));

        known.core.own_content_fingerprint = None;
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact), vec![known.clone()]),
        )
        .await;
        assert_eq!(
            storage
                .get_node(&known.core.scope, &known.core.id)
                .await
                .expect("hydrate cleared key"),
            known,
        );
    }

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
    /// hashes" query (SPEC §6.7.5:1623).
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
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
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

        let storage = store().await;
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
        let storage = store().await;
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
            let (sql, params) =
                SqliteStorage::work_recipient_removals_query(&scope, &card.core.id, committed(pin));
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
        let storage = store().await;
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
        let storage = store().await;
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
        let storage = store().await;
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
            let sql = format!("EXPLAIN QUERY PLAN {}", node_pairs_sql());
            let mut statement = conn.prepare(&sql)?;
            let plan = statement.query_map(rusqlite::params!["[]", "artifact", "test", "main", Snapshot::SCALE], |row| row.get::<_, String>(3))?.collect::<Result<Vec<_>, _>>()?;
            assert!(plan.iter().any(|line| line.starts_with("SEARCH nodes USING INDEX sqlite_autoindex_nodes_") && line.contains("scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_start<?")), "{plan:?}");
            assert!(plan.iter().any(|line| line.starts_with("SEARCH succ USING COVERING INDEX sqlite_autoindex_nodes_") && line.contains("scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_start>? AND version_start<?")), "{plan:?}");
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
            first.version.version_end = Some(w1);
            rows.push(first);
        }
        rows.push(make_node(&artifact, "overlay", w1.value()));
        rows.push(make_node(&artifact, "superseded", c3.value()));
        let mut deleted = make_node(&artifact, "deleted", c1.value());
        deleted.version.version_end = Some(c3);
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
        assert_eq!(old.version.version_start, Snapshot::new(1));
        assert_eq!(old.version.version_end, Some(Snapshot::new(2)));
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
        assert_eq!(row.version.version_start, Snapshot::new(1));
        assert_eq!(row.version.version_end, Some(Snapshot::new(2)));
    }

    /// Each of the five typed comparators returns the correct node set across a
    /// three-snapshot lineage (rows `[1,2)`, `[2,3)`, `[3,∞)`): `At` =
    /// point-in-time containment, the four inequalities select history by
    /// `version_start`. Out-of-range predicates return the empty set, never
    /// panic (fail-quiet-empty is correct here — an empty result is a valid
    /// answer, distinct from the typed errors the MCP resolver raises).
    #[tokio::test]
    async fn typed_comparators_select_the_right_history_sets() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // COMMITTED bands 1/2/3 (version_start = N*SCALE) — the range/history
        // comparators are committed-only (F2), so the lineage MUST be built on
        // band boundaries, not raw unscaled snapshots.
        for band in 1..=3 {
            let vs = Snapshot::committed(band).unwrap().value();
            let mut n = make_node(&artifact, "thing", vs);
            n.core.name = format!("v{band}-name").into();
            apply(&storage, make_changeset(scope.clone(), vec![n])).await;
        }

        // version_start values present: 1·SCALE, 2·SCALE, 3·SCALE.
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
        // Before(2·SCALE): version_start < 2·SCALE → v1.
        assert_eq!(
            names(Some(SnapshotPredicate::Before(s))).await,
            vec!["v1-name"]
        );
        // AtOrBefore(2·SCALE): version_start <= 2·SCALE → v1, v2.
        assert_eq!(
            names(Some(SnapshotPredicate::AtOrBefore(s))).await,
            vec!["v1-name", "v2-name"]
        );
        // After(2·SCALE): version_start > 2·SCALE → v3.
        assert_eq!(
            names(Some(SnapshotPredicate::After(s))).await,
            vec!["v3-name"]
        );
        // AtOrAfter(2·SCALE): version_start >= 2·SCALE → v2, v3.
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

    /// F2 falsification lock: a WORKING-band row (`version_start % SCALE != 0`,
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

        // The working row's version_start (1·SCALE+5) falls inside every one of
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

    /// DL-69 ruling-3 RETRO discriminator (nodes AND edges): a FRESH identity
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
        let mut changes = make_changeset(scope.clone(), vec![ghost]);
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
                assert_eq!(node.version.version_start, working);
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
                    assert_eq!(edge.version.version_start, working);
                }
            }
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
        cs.edges = vec![edge_between(&artifact, "ghost", "other", w.value())];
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

    /// DL-70 item-d P1-vanish discriminator: a committed original FIRST-EDITED
    /// this session (its committed row closed at a WORKING end-stamp
    /// `working(1,1)`, an open working successor above it) must STILL resolve its
    /// committed truth at `At(committed(*))` mid-session — a working end-stamp is
    /// a not-yet-promoted close and does NOT hide the row from committed
    /// time-travel. Pre-fix the `version_end > v` guard hid the original at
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
        committed.version.version_end = Some(w1);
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
    /// honor disjunct (`version_end % SCALE <> 0`) resurfaced the residue at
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
        stale.version.version_end = Some(w1);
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
        let mut stale_e = edge_between(&artifact, "orig", "dep", c1.value());
        stale_e.version.version_end = Some(w1);
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![stale_e];
                cs
            })
            .await
            .expect("seed stranded edge residue");
        let truth_e = edge_between(&artifact, "orig", "dep", c3.value());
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
            .map(|r| r.expect("edge").version.version_start.value())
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
        in_flight.version.version_end = Some(w1);
        let mut committed = make_node(&artifact, "closed", c1.value());
        committed.version.version_end = Some(c2);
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
    /// `version_start` (`committed(3) = 3*SCALE`). The ordinary `version_end > v`
    /// arm (now committed-end-only) must NOT resolve the working stamp, and the
    /// successor probe (now anchored on `version_start`, not `version_end`) must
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
        stale.version.version_end = Some(w31);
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

        let mut stale_e = edge_between(&artifact, "orig", "dep", c1.value());
        stale_e.version.version_end = Some(w31);
        storage
            .seed_raw({
                let mut cs = make_changeset(scope.clone(), vec![]);
                cs.edges = vec![stale_e];
                cs
            })
            .await
            .expect("seed boundary edge residue");
        let truth_e = edge_between(&artifact, "orig", "dep", c3.value());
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
            .map(|r| r.expect("edge").version.version_start.value())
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
    /// SQLite. Production edge paths always write `None` (EG1-gated, DL-33
    /// OQ2) — proven by the sibling `imports` edge from the production-shaped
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

    /// `graph_head` reports the OPEN node/edge counts + the greatest open
    /// `version_start` in scope, via the aggregate — the F1 poll marker.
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

    /// Head `version_start`s the read returned for the one revised identity.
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
                .map(|n| vec![n.version.version_start.value()]),
            RacingRead::Stream => {
                let q = NodeQuery {
                    scope: Some(scope.clone()),
                    ..Default::default()
                };
                storage
                    .nodes(q)
                    .map(|r| r.map(|n| n.version.version_start.value()))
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
                            "UPDATE nodes SET version_end = ?5
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND version_end IS NULL",
                            (sk.as_str(), aid.as_str(), br.as_str(), nid.as_str(), next),
                        )?;
                        paused_tx.send(()).expect("announce pause");
                        resume_rx
                            .recv_timeout(std::time::Duration::from_secs(60))
                            .expect("resume");
                        tx.execute(
                            "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                         file_path, locator_json, version_start, version_end, enrichment_json,
                         enrichment_status, review_due, review_pass, content, veracity,
                         embedding_rejected)
                     SELECT scope_kind, artifact_id, branch, node_id, kind, name,
                         file_path, locator_json, ?5, NULL, enrichment_json,
                         enrichment_status, review_due, review_pass, content, veracity,
                         embedding_rejected
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND version_end = ?5",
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
                        row.version.version_start,
                        row.version.version_end,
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
    fn named_versions_read(scope: &Scope, ids: &[NodeId], at: Snapshot) -> KeysetRead {
        let mut read = node_keyset_read(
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

    /// `version_start <= ?` lets the planner reach for the index on when a row opened,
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
        let (rebuilt, _) = named_versions_read(&scope, &ids, at)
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
                named_versions_read(&scope, &ids, at),
                row_to_node,
            )
            .await;
            assert_eq!(count, rows, "analyzed={analyzed}");
            assert!(
                steps < MOST_VM_STEPS,
                "the named read used {steps} VM steps, analyzed={analyzed}"
            );

            let mut forced = named_versions_read(&scope, &ids, at);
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
                     file_path, locator_json, version_start, version_end, enrichment_json,
                     enrichment_status, review_due, review_pass, content, veracity,
                     embedding_rejected, external_calls_json, split_label_json, structural_only)
                 SELECT scope_kind, artifact_id, 'mirror', node_id, kind, name,
                     file_path, locator_json, version_start, version_end, enrichment_json,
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
                        n.version.version_start.value(),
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
                    e.version.version_start.value(),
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
                    node_keyset_read(&node_q, NODE_COLUMNS),
                ));
                reads.push((format!("{label} edges {window}"), edge_keyset_read(&edge_q)));
            }
        }
        assert_eq!(reads.len(), 8);
        for (name, read) in reads {
            let after: Vec<Value> = read
                .keys
                .iter()
                .map(|key| {
                    if *key == "version_start" {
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
                plan.iter().any(|step| step.starts_with("SEARCH")),
                "{name}: the chunk scans instead of seeking: {plan:?}"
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
            .map(|n| (n.core.name.to_string(), n.version.version_start.value()))
            .collect();
        assert_eq!(
            seen,
            vec![("fn_0".into(), 1), ("fn_1".into(), 1), ("fn_2".into(), 2)]
        );
    }

    /// Nodes and edges written straight into the tables, cloned from one real
    /// row each so every clone decodes: `count` of each, alternating between
    /// the `main` and `mirror` branches so an unscoped read spans two scopes.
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
                 UPDATE seed_edge SET from_id = replace(from_id, '/fn_0', '/g_'),
                                      to_id = replace(to_id, '/fn_1', '/h_');",
                last = count - 1
            ))
            .await
            .expect("scratch tables");
        // Every clone is a version row of its own and takes a fresh uuid.
        let mut node_columns = column_list(storage, "nodes").await;
        node_columns.retain(|c| c != "uuid");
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
        let node_id = "node_id || printf('%06d', n.i)";
        let from_id = "from_id || printf('%06d', n.i)";
        let to_id = "to_id || printf('%06d', n.i)";
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO nodes ({}) SELECT {} FROM temp.seed_node, temp.n",
                    node_columns.join(", "),
                    pick(&node_columns, &[("branch", branch), ("node_id", node_id)])
                ),
                (),
            )
            .await
            .expect("clone nodes");
        storage
            .conn
            .execute(
                &format!(
                    "INSERT INTO edges ({}) SELECT {} FROM temp.seed_edge, temp.n",
                    edge_columns.join(", "),
                    pick(
                        &edge_columns,
                        &[("branch", branch), ("from_id", from_id), ("to_id", to_id)]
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
}
