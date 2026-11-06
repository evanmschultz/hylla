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
use crate::{SqliteError, SqliteStorage, scope_columns};

/// `kind`, `name` and `content` are cast to BLOB because each is raw text that
/// may legally contain U+0000 — a tier-2 node's `name` is its whole source
/// expression — and a BLOB is read by length. See
/// [`crate::text::blob_text`], the only thing permitted to read those positions.
const NODE_COLUMNS: &str = "scope_kind, artifact_id, branch, node_id, \
     CAST(kind AS BLOB) AS kind, CAST(name AS BLOB) AS name, \
     locator_json, version_start, version_end, enrichment_json, \
     CAST(content AS BLOB) AS content, veracity, embedding_rejected, external_calls_json, \
     split_label_json, structural_only";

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

fn count_payload(counter: &AtomicU64) {
    let _ = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        Some(value.saturating_add(1))
    });
}

const EDGE_COLUMNS: &str = "scope_kind, artifact_id, branch, from_id, to_id, edge_family, \
     relation_kind, algo_provenance, confidence, confidence_tier, version_start, version_end, \
     veracity, span_ordinal, span_start, span_end";

// Presence is the coverage contract, not status or nonempty summary.
const INVALID_COUNT_ENRICHMENT: &str = "hylla_invalid_count_enrichment(enrichment_json)";

/// Reuse the payload reader's exact enrichment and timestamp validation.
/// SQLite still reads enrichment bytes and Rust parses them inside the scalar
/// callback; only aggregate scalars leave the statement. This avoids Node
/// hydration and payload result transfer, not enrichment I/O or parsing.
///
/// # Errors
/// The driver's error if SQLite refuses the connection-local registration.
pub(crate) fn register_count_enrichment_validation(conn: &Connection) -> rusqlite::Result<()> {
    use rusqlite::functions::FunctionFlags;
    use rusqlite::types::ValueRef;

    conn.create_scalar_function(
        "hylla_invalid_count_enrichment",
        1,
        FunctionFlags::SQLITE_UTF8
            | FunctionFlags::SQLITE_DETERMINISTIC
            | FunctionFlags::SQLITE_DIRECTONLY,
        |ctx| {
            Ok(match ctx.get_raw(0) {
                ValueRef::Null => false,
                ValueRef::Text(bytes) => serde_json::from_slice::<Enrichment>(bytes).is_err(),
                _ => true,
            })
        },
    )
}

fn display_kind_predicate(table: &str) -> String {
    format!(
        "((json_array_length(?) = 0 OR {table}.kind IN (SELECT value FROM json_each(?))) AND {table}.kind NOT IN (SELECT value FROM json_each(?)))"
    )
}

fn display_kind_params(query: &hylla_storage::DisplayQuery) -> Vec<Value> {
    let include = serde_json::to_string(&query.include_kinds).expect("string kinds");
    vec![
        Value::Text(include.clone()),
        Value::Text(include),
        Value::Text(serde_json::to_string(&query.exclude_kinds).expect("string kinds")),
    ]
}

impl SqliteStorage {
    /// Counts the same version rows as `nodes`, without hydrating Nodes.
    /// A SQLite scalar callback parses enrichment bytes with the payload
    /// reader's type, including timestamp tuples. No node payload is returned;
    /// unrelated node fields remain payload-read checks.
    ///
    /// # Errors
    /// Typed cancellation, SQLite read failures, or malformed enrichment fields.
    pub async fn node_counts_with_context(
        &self,
        q: NodeQuery,
        context: hylla_storage::ReadContext,
    ) -> Result<hylla_storage::NodeCounts, SqliteError> {
        let (clauses, params) = node_predicates(&q);
        let sql = format!(
            "SELECT COUNT(*), COUNT(enrichment_json), \
             COALESCE(SUM({INVALID_COUNT_ENRICHMENT}), 0) FROM nodes WHERE {}",
            clauses.join(" AND ")
        );
        let statements = Arc::clone(&self.reader_node_count_statements);
        #[cfg(test)]
        let captured = Arc::clone(&self.node_count_sql);
        self.conn
            .with_read_context(context, move |conn| {
                let mut stmt = conn.prepare(&sql)?;
                count_payload(&statements);
                #[cfg(test)]
                captured
                    .lock()
                    .expect("node count SQL capture")
                    .push(sql.clone());
                let (total, summarized, invalid): (i64, i64, i64) = stmt
                    .query_row(rusqlite::params_from_iter(params.iter()), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?;
                if invalid != 0 {
                    return Err(SqliteError::CorruptRow(format!(
                        "{invalid} selected node rows have malformed enrichment fields"
                    )));
                }
                let total = u64::try_from(total)
                    .map_err(|_| SqliteError::CorruptRow("negative node count".into()))?;
                let summarized = u64::try_from(summarized).map_err(|_| {
                    SqliteError::CorruptRow("negative summarized node count".into())
                })?;
                Ok(hylla_storage::NodeCounts { total, summarized })
            })
            .await
    }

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
        let sql = format!(
            "SELECT {NODE_COLUMNS} FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND node_id = ?4 AND version_end IS NULL"
        );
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
        #[cfg(feature = "graph-diagnostics")]
        let request = hylla_sqlite::graph_diagnostics::Request::current();
        #[cfg(feature = "graph-diagnostics")]
        let invoked = std::time::Instant::now();
        let result = self
            .conn
            .with_read(move |conn| {
                #[cfg(feature = "graph-diagnostics")]
                let callback_started = std::time::Instant::now();
                #[cfg(feature = "graph-diagnostics")]
                if let Some(request) = request {
                    request.record("storage_callback_entry", invoked);
                }
                let result = (|| {
                    #[cfg(feature = "graph-diagnostics")]
                    let started = std::time::Instant::now();
                    let nodes = head_count_max(conn, "nodes", scope.as_ref());
                    #[cfg(feature = "graph-diagnostics")]
                    if let Some(request) = request {
                        request.record("nodes_sql", started);
                    }
                    let (node_count, node_max) = nodes?;
                    #[cfg(feature = "graph-diagnostics")]
                    let started = std::time::Instant::now();
                    let edges = head_count_max(conn, "edges", scope.as_ref());
                    #[cfg(feature = "graph-diagnostics")]
                    if let Some(request) = request {
                        request.record("edges_sql", started);
                    }
                    let (edge_count, edge_max) = edges?;
                    Ok(GraphHead {
                        node_count,
                        edge_count,
                        max_snapshot: node_max.max(edge_max),
                    })
                })();
                #[cfg(feature = "graph-diagnostics")]
                if let Some(request) = request {
                    request.record("storage_callback_end", callback_started);
                }
                result
            })
            .await;
        #[cfg(feature = "graph-diagnostics")]
        if let Some(request) = request {
            request.record("storage_return", invoked);
        }
        result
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
        let mut read = node_keyset_read(
            &NodeQuery {
                scope: Some(scope.clone()),
                kinds: vec!["work.question".into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            },
            NODE_ID_COLUMN,
        );
        read.clauses
            .push("CASE WHEN json_valid(content) THEN json_extract(content, '$.settings_approval.state') = 'request' ELSE 1 END".into());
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
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_node_id,
            STREAM_CHUNK_ROWS,
        ))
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

    /// Reads board ordering fields without mapping unrelated discussion payloads.
    ///
    /// # Errors
    /// Invalid stored fields, dangling thread endpoints or storage failure.
    pub async fn work_card_facts(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, SqliteError> {
        let (sql, params) = Self::work_card_facts_query_with_metadata(
            scope,
            at,
            self.work_projection_schema
                .load(std::sync::atomic::Ordering::Acquire),
        );
        self.read_card_facts(sql, params).await
    }

    #[cfg(test)]
    fn work_card_facts_query(scope: &Scope, at: Snapshot) -> (String, Vec<Value>) {
        Self::work_card_facts_query_with_metadata(scope, at, false)
    }

    fn work_card_facts_query_with_metadata(
        scope: &Scope,
        at: Snapshot,
        metadata: bool,
    ) -> (String, Vec<Value>) {
        let (node_clauses, mut params) = node_predicates(&NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        });
        let (edge_clauses, edge_params) = edge_predicates(&EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..EdgeQuery::default()
        });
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
        let sql = format!(
            "WITH cards AS (SELECT nodes.rowid AS stored_row, nodes.name,
                 CASE WHEN json_valid({COMPACT_CARD_CONTENT}) THEN {COMPACT_CARD_CONTENT} ELSE '{{}}' END AS content,
                 json_valid({COMPACT_CARD_CONTENT}) AS valid_content FROM nodes WHERE kind='work.card'),
             n AS (SELECT rowid AS stored_row, node_id, kind, version_start FROM nodes WHERE {}),
             e AS MATERIALIZED (SELECT from_id, to_id, relation_kind FROM edges WHERE {}),
             activity AS (
                 SELECT e.to_id AS card, n.version_start AS stamp, n.node_id IS NULL AS missing
                 FROM e LEFT JOIN n ON n.node_id = e.from_id WHERE e.relation_kind = 'on'
                 UNION ALL
                 SELECT on_edge.to_id, n.version_start, n.node_id IS NULL
                 FROM e on_edge JOIN e answer ON answer.to_id = on_edge.from_id AND answer.relation_kind = 'answers'
                 LEFT JOIN n ON n.node_id = answer.from_id WHERE on_edge.relation_kind = 'on'
             ),
             grouped AS (SELECT card, MAX(stamp) AS latest, MAX(missing) AS missing FROM activity GROUP BY card),
             firsts AS (SELECT node_id, MIN(version_start) AS first_start FROM nodes
                 WHERE scope_kind = ? AND artifact_id = ? AND branch = ? AND version_start <= ?
                 AND (version_start < ? OR version_start % ? = 0) GROUP BY node_id)
             SELECT n.node_id, CAST(card.name AS BLOB), CAST(json_extract(card.content, '$.column') AS BLOB),
                 CAST(CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM e WHERE e.from_id = n.node_id AND e.relation_kind = 'step_of')
                     THEN json_extract(card.content, '$.body') END AS BLOB),
                 json_type(card.content, '$.archived'), json_type(card.content, '$.pinned'),
                 n.version_start, firsts.first_start, MAX(n.version_start, COALESCE(grouped.latest, n.version_start)),
                 COALESCE(grouped.missing, 0), json_type(card.content, '$.column'),
                 CASE WHEN json_extract(card.content, '$.column') IS NULL
                     AND EXISTS (SELECT 1 FROM e WHERE e.from_id = n.node_id AND e.relation_kind = 'step_of')
                     THEN json_type(card.content, '$.body') END, card.valid_content
             FROM n JOIN cards card ON card.stored_row = n.stored_row
             JOIN firsts ON firsts.node_id = n.node_id
             LEFT JOIN grouped ON grouped.card = n.node_id WHERE n.kind = 'work.card' ORDER BY n.node_id",
            node_clauses.join(" AND "), edge_clauses.join(" AND ")
        );
        let sql = if metadata {
            sql
        } else {
            sql.replace(COMPACT_CARD_CONTENT, "nodes.content")
        };
        (sql, params)
    }

    async fn read_card_facts(
        &self,
        sql: String,
        params: Vec<Value>,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, SqliteError> {
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut facts = Vec::new();
                while let Some(row) = rows.next()? {
                    if !row.get::<_, bool>(12)? {
                        let id: String = row.get(0)?;
                        return Err(SqliteError::WorkNodeCorrupt {
                            id: parse_node_id(&id)?,
                            reason: "content is not valid JSON".into(),
                        });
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
                    if row.get::<_, i64>(9)? != 0 {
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
                    let id: String = row.get(0)?;
                    facts.push(hylla_storage::WorkCardFacts {
                        id: parse_node_id(&id)?,
                        key: crate::text::blob_text(row, 1, "name")?
                            .ok_or_else(|| SqliteError::CorruptRow("card name is NULL".into()))?,
                        column: crate::text::blob_text(row, 2, "column")?,
                        step_column: crate::text::blob_text(row, 3, "step column")?,
                        archived: flag(4)?,
                        pinned: flag(5)?,
                        current_start: Snapshot::new(row.get(6)?),
                        first_start: Snapshot::new(row.get(7)?),
                        thread_latest: Snapshot::new(row.get(8)?),
                    });
                }
                Ok(facts)
            })
            .await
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

    /// Streams every node matching `q`, cursor-drained internally — the
    /// DEFAULT read shape. A caller draining this to completion sees every
    /// matching row; there is no implicit page-size cap.
    pub fn nodes(&self, q: NodeQuery) -> BoxStream<'static, Result<Node, SqliteError>> {
        self.nodes_chunked(q, STREAM_CHUNK_ROWS)
    }

    /// Child presence covers all open edges of the node's scope, not drawn children.
    pub fn display_nodes_with_context(
        &self,
        scope: Scope,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<hylla_storage::DisplayNode, SqliteError>> {
        self.selected_display_nodes_with_context(
            hylla_storage::DisplayQuery {
                scope,
                include_kinds: Vec::new(),
                exclude_kinds: Vec::new(),
            },
            context,
        )
    }

    pub fn selected_display_nodes_with_context(
        &self,
        query: hylla_storage::DisplayQuery,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<hylla_storage::DisplayNode, SqliteError>> {
        let mut read = node_keyset_read(
            &NodeQuery {
                scope: Some(query.scope.clone()),
                ..Default::default()
            },
            "node_id, CAST(name AS BLOB), CAST(kind AS BLOB), enrichment_json IS NOT NULL, EXISTS (SELECT 1 FROM edges WHERE edges.scope_kind = nodes.scope_kind AND edges.artifact_id = nodes.artifact_id AND edges.branch = nodes.branch AND edges.from_id = nodes.node_id AND edges.edge_family = 'contains' AND edges.version_end IS NULL)",
        );
        read.clauses.push(display_kind_predicate("nodes"));
        read.params.extend(display_kind_params(&query));
        let decoded = Arc::clone(&self.reader_display_node_decode_rows);
        Box::pin(row_stream_with_context(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&decoded);
                Ok(hylla_storage::DisplayNode {
                    id: parse_node_id(&row.get::<_, String>(0)?)?,
                    name: crate::text::blob_text(row, 1, "name")?
                        .ok_or_else(|| SqliteError::CorruptRow("NULL name".into()))?,
                    kind: crate::text::blob_text(row, 2, "kind")?
                        .ok_or_else(|| SqliteError::CorruptRow("NULL kind".into()))?,
                    enriched: row.get(3)?,
                    has_children: row.get(4)?,
                })
            },
            STREAM_CHUNK_ROWS,
            context,
        ))
    }

    /// Shares HEAD/scope predicates and the full relation key with ordinary edge reads.
    pub fn display_edges_with_context(
        &self,
        scope: Scope,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<hylla_storage::DisplayEdge, SqliteError>> {
        let mut read = edge_keyset_read(&EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        read.projection = "from_id, to_id, edge_family, relation_kind";
        Box::pin(row_stream_with_context(
            self.conn.clone(),
            read,
            row_to_display_edge,
            STREAM_CHUNK_ROWS,
            context,
        ))
    }

    pub async fn display_node_counts_with_context(
        &self,
        query: hylla_storage::DisplayQuery,
        context: hylla_storage::ReadContext,
    ) -> Result<hylla_storage::DisplayNodeCounts, SqliteError> {
        let (clauses, scope_params) = node_predicates(&NodeQuery {
            scope: Some(query.scope.clone()),
            ..Default::default()
        });
        let sql = format!(
            "SELECT CAST(kind AS BLOB), COUNT(*), {} FROM nodes WHERE {} GROUP BY kind",
            display_kind_predicate("nodes"),
            clauses.join(" AND ")
        );
        let mut params = display_kind_params(&query);
        params.extend(scope_params);
        self.conn
            .with_read_context(context, move |conn| {
                let mut statement = conn.prepare(&sql)?;
                let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                let mut counts = hylla_storage::DisplayNodeCounts::default();
                while let Some(row) = rows.next()? {
                    let kind = crate::text::blob_text(row, 0, "kind")?
                        .ok_or_else(|| SqliteError::CorruptRow("NULL kind".into()))?;
                    let count = u64::try_from(row.get::<_, i64>(1)?)
                        .map_err(|_| SqliteError::CorruptRow("negative display count".into()))?;
                    counts.raw += count;
                    if !row.get::<_, bool>(2)? {
                        counts.excluded_by_kind.insert(kind, count);
                    }
                }
                Ok(counts)
            })
            .await
    }

    pub fn classified_display_edges_with_context(
        &self,
        query: hylla_storage::DisplayQuery,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<hylla_storage::ClassifiedDisplayEdge, SqliteError>> {
        let mut read = edge_keyset_read(&EdgeQuery {
            scope: Some(query.scope.clone()),
            ..Default::default()
        });
        read.projection = "from_id, to_id, edge_family, relation_kind, CASE WHEN NOT EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind=edges.scope_kind AND n.artifact_id=edges.artifact_id AND n.branch=edges.branch AND n.node_id=edges.from_id AND n.version_end IS NULL) OR NOT EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind=edges.scope_kind AND n.artifact_id=edges.artifact_id AND n.branch=edges.branch AND n.node_id=edges.to_id AND n.version_end IS NULL) THEN 2 WHEN NOT EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind=edges.scope_kind AND n.artifact_id=edges.artifact_id AND n.branch=edges.branch AND n.node_id=edges.from_id AND n.version_end IS NULL AND ((json_array_length(?)=0 OR n.kind IN (SELECT value FROM json_each(?))) AND n.kind NOT IN (SELECT value FROM json_each(?)))) OR NOT EXISTS (SELECT 1 FROM nodes n WHERE n.scope_kind=edges.scope_kind AND n.artifact_id=edges.artifact_id AND n.branch=edges.branch AND n.node_id=edges.to_id AND n.version_end IS NULL AND ((json_array_length(?)=0 OR n.kind IN (SELECT value FROM json_each(?))) AND n.kind NOT IN (SELECT value FROM json_each(?)))) THEN 1 ELSE 0 END";
        let mut params = display_kind_params(&query);
        params.extend(display_kind_params(&query));
        params.extend(read.params);
        read.params = params;
        Box::pin(row_stream_with_context(
            self.conn.clone(),
            read,
            |row| {
                let edge = row_to_display_edge(row)?;
                let class = match row.get::<_, i64>(4)? {
                    0 => hylla_storage::DisplayEdgeClass::Drawn,
                    1 => hylla_storage::DisplayEdgeClass::Filtered,
                    2 => hylla_storage::DisplayEdgeClass::Unresolved,
                    other => {
                        return Err(SqliteError::CorruptRow(format!(
                            "invalid display edge class {other}"
                        )));
                    }
                };
                Ok(hylla_storage::ClassifiedDisplayEdge { edge, class })
            },
            STREAM_CHUNK_ROWS,
            context,
        ))
    }

    pub fn nodes_with_context(
        &self,
        q: NodeQuery,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<Node, SqliteError>> {
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        Box::pin(row_stream_with_context(
            self.conn.clone(),
            node_keyset_read(&q, NODE_COLUMNS),
            move |row| {
                count_payload(&payload_rows);
                row_to_node(row)
            },
            STREAM_CHUNK_ROWS,
            context,
        ))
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
        read.clauses
            .push("node_id IN (SELECT value FROM json_each(?))".into());
        read.params.push(Value::Text(
            serde_json::to_string(ids).expect("node identities"),
        ));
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
            "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, version_start, version_end, enrichment_json, CAST(CASE WHEN NOT json_valid(nodes.content) THEN nodes.content WHEN EXISTS(SELECT 1 FROM work_addressed_projection_state state WHERE state.scope_kind=nodes.scope_kind AND state.artifact_id=nodes.artifact_id AND state.branch=nodes.branch AND state.validated_generation=state.generation) THEN (SELECT validation_content FROM work_addressed_versions route WHERE route.scope_kind=nodes.scope_kind AND route.artifact_id=nodes.artifact_id AND route.branch=nodes.branch AND route.node_id=nodes.node_id AND route.version_start=nodes.version_start) WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only",
        );
        read.clauses
            .push("node_id IN (SELECT value FROM json_each(?))".into());
        read.params.push(Value::Text(
            serde_json::to_string(ids).expect("node identities"),
        ));
        if !self
            .work_projection_schema
            .load(std::sync::atomic::Ordering::Acquire)
        {
            read.projection = "scope_kind, artifact_id, branch, node_id, CAST(kind AS BLOB), CAST(name AS BLOB), locator_json, version_start, version_end, enrichment_json, CAST(CASE WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.body') = 'text' THEN json_set(content, '$.body', '') ELSE content END ELSE content END AS BLOB), veracity, embedding_rejected, external_calls_json, split_label_json, structural_only";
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
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_edge,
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
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            row_to_edge,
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
        // Readiness and source rows are checked in the same statement snapshot.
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
        self.node_ids_with_context(q, hylla_storage::ReadContext::default())
    }

    /// Keeps membership payload-free while sharing cancellation across cursor chunks.
    pub fn node_ids_with_context(
        &self,
        q: NodeQuery,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<NodeId, SqliteError>> {
        let read = node_keyset_read(&q, NODE_ID_COLUMN);
        Box::pin(row_stream_with_context_observed(
            self.conn.clone(),
            read,
            row_to_node_id,
            STREAM_CHUNK_ROWS,
            context,
            Some(Arc::clone(&self.reader_node_id_statements)),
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

    pub fn edges_with_context(
        &self,
        q: EdgeQuery,
        context: hylla_storage::ReadContext,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        let decoded = Arc::clone(&self.reader_edge_decode_rows);
        Box::pin(row_stream_with_context(
            self.conn.clone(),
            edge_keyset_read(&q),
            move |row| {
                count_payload(&decoded);
                row_to_edge(row)
            },
            STREAM_CHUNK_ROWS,
            context,
        ))
    }

    /// [`SqliteStorage::edges`] fetching `chunk_rows` rows per statement.
    pub(crate) fn edges_chunked(
        &self,
        q: EdgeQuery,
        chunk_rows: NonZeroU32,
    ) -> BoxStream<'static, Result<Edge, SqliteError>> {
        let read = edge_keyset_read(&q);
        let decoded = Arc::clone(&self.reader_edge_decode_rows);
        Box::pin(row_stream(
            self.conn.clone(),
            read,
            move |row| {
                count_payload(&decoded);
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
        self.keyset_page(read, ResumeKind::Edge, row_to_edge, limit, after)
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
    let mut high = 0_i64;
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

/// A stream read, restated once per chunk: the projection, table and filters
/// never change, and each chunk resumes strictly after the previous chunk's
/// last `keys`.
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
}

impl KeysetRead {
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
        if let Some(after) = after {
            // Prune consumed identities before SQLite seeks each member of a bulk IN set.
            let endpoint = self.keys[0];
            let bulk_clause = format!("{endpoint} IN (SELECT value FROM json_each(?))");
            if let Some(index) = clauses.iter().position(|clause| clause == &bulk_clause) {
                let parameter = clauses[..index]
                    .iter()
                    .map(|clause| clause.matches('?').count())
                    .sum::<usize>();
                if let (Some(Value::Text(json)), Value::Text(cursor)) =
                    (params.get_mut(parameter), &after[0])
                {
                    let mut ids: Vec<String> = serde_json::from_str(json)?;
                    // One identity can span chunks when the cursor also contains a version.
                    ids.retain(|id| id >= cursor);
                    *json = serde_json::to_string(&ids)?;
                }
            }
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
    row_stream_with_context(
        handle,
        read,
        decode,
        chunk_rows,
        hylla_storage::ReadContext::default(),
    )
}

fn row_stream_with_context<T: Send + 'static>(
    handle: Conn,
    read: KeysetRead,
    decode: impl Fn(&Row<'_>) -> Result<T, SqliteError> + Send + Sync + 'static,
    chunk_rows: NonZeroU32,
    context: hylla_storage::ReadContext,
) -> impl futures::Stream<Item = Result<T, SqliteError>> {
    row_stream_with_context_observed(handle, read, decode, chunk_rows, context, None)
}

fn row_stream_with_context_observed<T: Send + 'static>(
    handle: Conn,
    read: KeysetRead,
    decode: impl Fn(&Row<'_>) -> Result<T, SqliteError> + Send + Sync + 'static,
    chunk_rows: NonZeroU32,
    context: hylla_storage::ReadContext,
    statement_count: Option<Arc<std::sync::atomic::AtomicU64>>,
) -> impl futures::Stream<Item = Result<T, SqliteError>> {
    let state = ChunkedStream {
        context,
        statement_count,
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
            if state.context.is_cancelled() {
                return Err(SqliteError::from(hylla_sqlite::Fault::ReadCancelled));
            }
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
    context: hylla_storage::ReadContext,
    statement_count: Option<Arc<std::sync::atomic::AtomicU64>>,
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
        let (sql, params) = self
            .read
            .chunk_sql(self.after.as_deref(), self.chunk_rows)?;
        #[cfg(test)]
        record_issued_statement(&sql);
        let decode = Arc::clone(&self.decode);
        let keys = self.read.keys.clone();
        let context = self.context.clone();
        let statement_count = self.statement_count.clone();
        let (chunk, last_key) = self
            .handle
            .with_read_context(self.context.clone(), move |conn| {
                if let Some(count) = &statement_count {
                    count_payload(count);
                }
                let mut stmt = conn.prepare(&sql)?;
                let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut chunk = Vec::new();
                let mut last_key = None;
                while let Some(row) = rows.next()? {
                    if context.is_cancelled() {
                        return Err(SqliteError::from(hylla_sqlite::Fault::ReadCancelled));
                    }
                    chunk.push(decode(row)?);
                    last_key = Some(chunk_row_key(row, &keys, keys.len())?);
                }
                Ok((chunk, last_key))
            })
            .await?;
        // A short chunk is the last one; a full chunk may have been the last
        // too, and the next, empty, chunk says so.
        self.exhausted = i64::try_from(chunk.len()).is_ok_and(|fetched| fetched < self.chunk_rows);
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

/// Builds the `WHERE` predicate clauses + bound params shared by every
/// `nodes`/`nodes_page` query, from `q`'s filters.
pub(crate) fn node_predicates(q: &NodeQuery) -> (Vec<String>, Vec<Value>) {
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
pub(crate) fn edge_predicates(q: &EdgeQuery) -> (Vec<String>, Vec<Value>) {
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
    match pred {
        None => clauses.push("version_end IS NULL".to_string()),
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
        table: "nodes",
        clauses,
        params,
        keys,
    }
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
        table: "edges",
        clauses,
        params,
        keys,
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
    // Target-first pagination avoids sorting every matching target again per chunk.
    if incoming {
        read.table = "edges INDEXED BY idx_edges_into";
        read.keys = vec!["to_id", "from_id", "edge_family", "relation_kind"];
    }
    let endpoint = if incoming { "to_id" } else { "from_id" };
    read.clauses
        .push(format!("{endpoint} IN (SELECT value FROM json_each(?))"));
    read.params.push(Value::Text(
        serde_json::to_string(ids).expect("node identities"),
    ));
    read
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
pub(crate) fn confidence_tier_from_str(raw: &str) -> Result<ConfidenceTier, SqliteError> {
    match raw {
        "EXTRACTED" => Ok(ConfidenceTier::Extracted),
        "INFERRED" => Ok(ConfidenceTier::Inferred),
        "AMBIGUOUS" => Ok(ConfidenceTier::Ambiguous),
        other => Err(SqliteError::CorruptRow(format!(
            "unknown stored confidence_tier: {other:?}"
        ))),
    }
}

pub(crate) fn row_to_display_edge(
    row: &Row<'_>,
) -> Result<hylla_storage::DisplayEdge, SqliteError> {
    let from = parse_node_id(&row.get::<_, String>(0)?)?;
    let to = parse_node_id(&row.get::<_, String>(1)?)?;
    let family: String = row.get(2)?;
    let edge_family = EdgeFamily::from_token(&family).ok_or_else(|| {
        SqliteError::CorruptRow(format!("unknown stored edge_family: {family:?}"))
    })?;
    let relation: String = row.get(3)?;
    let relation_kind = (!relation.is_empty()).then_some(relation);
    edge_family
        .validate_relation_kind(relation_kind.as_deref())
        .map_err(|error| SqliteError::CorruptRow(error.to_string()))?;
    if from == to
        && !(edge_family == EdgeFamily::DependsOn && relation_kind.as_deref() == Some("calls"))
    {
        return Err(SqliteError::CorruptRow(
            "invalid display edge self-loop".into(),
        ));
    }
    Ok(hylla_storage::DisplayEdge {
        from,
        to,
        edge_family,
        relation_kind,
    })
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

    /// VM instructions distinguish a bounded lookup from an index range walk,
    /// even when both return one row and report no full-table scan.
    #[tokio::test]
    async fn graph_head_steady_read_work_is_bounded_as_open_graph_grows() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut previous = 0;
        let mut costs = Vec::new();
        for count in [16, 256, 4096] {
            let nodes = (previous..count)
                .map(|index| make_node(&artifact, &format!("head-{index:05}"), 1))
                .collect();
            let edges = (previous..count)
                .map(|index| {
                    edge_between(
                        &artifact,
                        &format!("head-{index:05}"),
                        &format!("head-{:05}", if index == 0 { 1 } else { 0 }),
                        1,
                    )
                })
                .collect();
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges,
                })
                .await
                .expect("real open graph fixture");
            let head = storage.graph_head(Some(scope.clone())).await.expect("head");
            assert_eq!(
                (head.node_count, head.edge_count, head.max_snapshot),
                (count, count, 1)
            );
            let measured_scope = scope.clone();
            let measured = storage
                .conn
                .with_read(move |conn| {
                    let mut measured = Vec::new();
                    for selected in [Some(&measured_scope), None] {
                        for table in ["nodes", "edges"] {
                            // Warm the same production helper before measuring its next call.
                            assert_eq!(head_count_max(conn, table, selected)?, (count, 1));
                            let instructions = Arc::new(AtomicU64::new(0));
                            let captured = Arc::clone(&instructions);
                            conn.progress_handler(
                                1,
                                Some(move || {
                                    captured.fetch_add(1, Ordering::Relaxed);
                                    false
                                }),
                            )?;
                            let result = head_count_max(conn, table, selected);
                            conn.progress_handler(0, None::<fn() -> bool>)?;
                            assert_eq!(result?, (count, 1), "measurement must read the exact head");
                            let steps = instructions.load(Ordering::Relaxed);
                            assert!(steps > 0, "progress callback must observe real SQLite work");
                            measured.push(steps);
                        }
                    }
                    Ok(measured)
                })
                .await
                .expect("measure production head helpers");
            costs.push(measured);
            previous = count;
        }
        for (index, label) in [
            "scoped nodes",
            "scoped edges",
            "global nodes",
            "global edges",
        ]
        .into_iter()
        .enumerate()
        {
            let small = costs[0][index];
            for large in [&costs[1], &costs[2]] {
                assert!(
                    large[index] <= small + small / 10 + 128,
                    "{label}: steady head read must not walk open rows; VM instructions by graph size: {costs:?}"
                );
            }
        }
    }

    /// A maximum can decrease when its last open row closes or disappears.
    /// A monotonic high-water mark cannot substitute for this live marker.
    #[tokio::test]
    async fn graph_head_max_removal_branch_move_and_rollback_keep_exact_open_marker() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mut changes = make_changeset(
            scope.clone(),
            vec![
                make_node(&artifact, "head-a", 3),
                make_node(&artifact, "head-b", 3),
            ],
        );
        changes
            .edges
            .push(edge_between(&artifact, "head-a", "head-b", 3));
        storage.apply(changes).await.expect("initial graph");
        let mut changes = make_changeset(scope.clone(), Vec::new());
        changes
            .edges
            .push(edge_between(&artifact, "head-a", "head-b", 7));
        storage.apply(changes).await.expect("edge owns maximum");
        let head = storage.graph_head(Some(scope.clone())).await.expect("head");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (2, 1, 7)
        );
        let selected = scope.clone();
        storage.conn.with_conn(move |conn| {
            let (kind, artifact, branch) = scope_columns(&selected);
            let transaction = conn.transaction()?;
            transaction.execute(
                "UPDATE edges SET version_end=8 WHERE scope_kind=? AND artifact_id=? AND branch=? AND version_end IS NULL",
                (kind, artifact, branch),
            )?;
            assert_eq!(head_count_max(&transaction, "edges", Some(&selected))?, (0, 0));
            transaction.rollback()?;
            Ok(())
        }).await.expect("rolled-back close");
        let head = storage
            .graph_head(Some(scope.clone()))
            .await
            .expect("unchanged after rollback");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (2, 1, 7)
        );
        let selected = scope.clone();
        storage.conn.with_conn(move |conn| {
            let (kind, artifact, branch) = scope_columns(&selected);
            conn.execute(
                "UPDATE edges SET version_end=8 WHERE scope_kind=? AND artifact_id=? AND branch=? AND version_end IS NULL",
                (kind, artifact, branch),
            )?;
            Ok(())
        }).await.expect("committed close of maximum edge");
        let head = storage
            .graph_head(Some(scope.clone()))
            .await
            .expect("node maximum remains");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (2, 0, 3)
        );
        let selected = scope.clone();
        storage.conn.with_conn(move |conn| {
            let (kind, artifact, branch) = scope_columns(&selected);
            conn.execute(
                "UPDATE nodes SET branch='head-other' WHERE scope_kind=? AND artifact_id=? AND branch=?",
                (kind, artifact, branch),
            )?;
            Ok(())
        }).await.expect("move open rows to another scope");
        let head = storage
            .graph_head(Some(scope.clone()))
            .await
            .expect("empty original scope");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (0, 0, 0)
        );
        let other = Scope::Artifact(
            ArtifactRef::new(artifact.artifact_id.as_str(), "head-other").expect("other branch"),
        );
        let head = storage
            .graph_head(Some(other.clone()))
            .await
            .expect("destination scope");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (2, 0, 3)
        );
        storage
            .conn
            .with_conn(move |conn| {
                let (kind, artifact, branch) = scope_columns(&other);
                conn.execute(
                    "DELETE FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=?",
                    (kind, artifact, branch),
                )?;
                Ok(())
            })
            .await
            .expect("remove final open rows");
        let head = storage
            .graph_head(None)
            .await
            .expect("closed edge cannot keep a head alive");
        assert_eq!(
            (head.node_count, head.edge_count, head.max_snapshot),
            (0, 0, 0)
        );
    }

    #[tokio::test]
    async fn display_projection_cancellation_covers_buffered_rows_and_next_chunks() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: (0..301)
                    .map(|index| make_node(&artifact, &format!("node-{index:04}"), 1))
                    .collect(),
                edges: Vec::new(),
            })
            .await
            .expect("seed multiple chunks");
        for cancel_after in [1, 256] {
            let context = hylla_storage::ReadContext::default();
            let mut stream = storage.display_nodes_with_context(scope.clone(), context.clone());
            for _ in 0..cancel_after {
                stream.next().await.expect("row").expect("accepted control");
            }
            context.cancel();
            assert!(stream.next().await.expect("cancellation result").is_err());
        }
    }

    #[tokio::test]
    async fn display_projection_keeps_scope_head_parallel_loops_and_all_children() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = make_node(&artifact, "parent", 1);
        let mut filtered = make_node(&artifact, "filtered", 1);
        filtered.core.kind = "code.ImportTarget".into();
        let closed = make_node(&artifact, "closed", 1);
        let orphan = NodeIdBuilder::new(&artifact).segment("orphan").build();
        let edge = |from: NodeId, to: NodeId, family, relation: Option<&str>| Edge {
            from,
            to,
            edge_family: family,
            relation_kind: relation.map(Into::into),
            scope: scope.clone(),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: Tier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), filtered.clone(), closed.clone()],
                edges: vec![
                    edge(
                        parent.core.id.clone(),
                        filtered.core.id.clone(),
                        EdgeFamily::Contains,
                        None,
                    ),
                    edge(
                        parent.core.id.clone(),
                        orphan.clone(),
                        EdgeFamily::Contains,
                        None,
                    ),
                    edge(
                        parent.core.id.clone(),
                        orphan.clone(),
                        EdgeFamily::DependsOn,
                        Some("imports"),
                    ),
                    edge(
                        parent.core.id.clone(),
                        orphan.clone(),
                        EdgeFamily::DependsOn,
                        Some("calls"),
                    ),
                    edge(
                        parent.core.id.clone(),
                        parent.core.id.clone(),
                        EdgeFamily::DependsOn,
                        Some("calls"),
                    ),
                    edge(
                        closed.core.id.clone(),
                        parent.core.id.clone(),
                        EdgeFamily::Contains,
                        None,
                    ),
                    edge(
                        filtered.core.id.clone(),
                        parent.core.id.clone(),
                        EdgeFamily::Contains,
                        None,
                    ),
                ],
            })
            .await
            .expect("seed");
        let other = ArtifactRef::new("other-display", "main").unwrap();
        let other_parent = make_node(&other, "parent", 1);
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(other.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![other_parent],
                edges: vec![Edge {
                    scope: Scope::Artifact(other),
                    ..edge(
                        filtered.core.id.clone(),
                        parent.core.id.clone(),
                        EdgeFamily::Contains,
                        None,
                    )
                }],
            })
            .await
            .expect("foreign scope");
        let closed_id = closed.core.id.to_string();
        let filtered_id = filtered.core.id.to_string();
        storage
            .conn
            .with_conn(move |conn| {
                conn.execute(
                    "UPDATE nodes SET version_end = 2 WHERE node_id = ?",
                    [&closed_id],
                )?;
                conn.execute(
                    "UPDATE edges SET version_end = 2 WHERE from_id IN (?, ?)",
                    [&closed_id, &filtered_id],
                )?;
                Ok(())
            })
            .await
            .expect("close history");
        let context = hylla_storage::ReadContext::default();
        let nodes: Vec<_> = storage
            .display_nodes_with_context(scope.clone(), context.clone())
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<_, _>>()
            .expect("nodes");
        assert_eq!(nodes.len(), 2);
        let drawn = nodes
            .iter()
            .find(|row| row.id == parent.core.id)
            .expect("parent");
        assert!(
            drawn.has_children,
            "filtered and unresolved children still fold"
        );
        assert!(
            !nodes
                .iter()
                .find(|row| row.id == filtered.core.id)
                .unwrap()
                .has_children,
            "closed Contains edges do not fold"
        );
        let edges = storage
            .display_edges_with_context(scope, context)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
            .expect("edges");
        assert_eq!(edges.len(), 5);
        assert_eq!(edges.iter().filter(|row| row.to == orphan).count(), 3);
        assert_eq!(edges.iter().filter(|row| row.from == row.to).count(), 1);
        assert_eq!(storage.reader_payload_row_count(), 0);
        assert_eq!(storage.reader_edge_stream_decode_count(), 0);
    }

    #[tokio::test]
    async fn node_counts_through_trait_keep_scope_history_and_working_without_payloads() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let first = Snapshot::committed(1).unwrap();
        let second = Snapshot::committed(2).unwrap();
        let working = Snapshot::working(2, 1).unwrap();
        let mut enriched = make_node(&artifact, "revised", first.value());
        enriched.core.content = Some("aggregate payload".repeat(1024));
        enriched.enrichment = Some(Enrichment {
            algo_provenance: "test".into(),
            algo_version: "1".into(),
            review_due: true,
            last_reviewed_at: None,
            review_pass: 0,
            status: hylla_model::EnrichmentStatus::EnrichmentIneligible,
            summary: String::new(),
        });
        storage
            .apply(make_changeset(
                scope.clone(),
                vec![enriched, make_node(&artifact, "unchanged", first.value())],
            ))
            .await
            .unwrap();
        storage
            .apply(make_changeset(
                scope.clone(),
                vec![make_node(&artifact, "revised", second.value())],
            ))
            .await
            .unwrap();
        storage
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Open(
                hylla_storage::WorkingOpen {
                    node: make_node(&artifact, "working", working.value()),
                },
            )])
            .await
            .unwrap();
        let other = ArtifactRef::new(artifact.artifact_id.as_str(), "other").unwrap();
        let other_scope = Scope::Artifact(other.clone());
        storage
            .apply(make_changeset(
                other_scope.clone(),
                vec![make_node(&other, "other", first.value())],
            ))
            .await
            .unwrap();
        let by_trait: &dyn hylla_storage::Storage = &storage;
        let before = storage.reader_payload_row_count();
        for (selected_scope, snapshot, total, summarized) in [
            (Some(scope.clone()), None, 3, 0),
            (
                Some(scope.clone()),
                Some(SnapshotPredicate::at(first)),
                2,
                1,
            ),
            (
                Some(scope.clone()),
                Some(SnapshotPredicate::at(second)),
                2,
                0,
            ),
            (Some(scope), Some(SnapshotPredicate::at(working)), 3, 0),
            (Some(other_scope), None, 1, 0),
            (None, None, 4, 0),
        ] {
            storage.node_count_sql.lock().unwrap().clear();
            let counts = by_trait
                .node_counts_with_context(
                    NodeQuery {
                        scope: selected_scope,
                        snapshot,
                        ..Default::default()
                    },
                    hylla_storage::ReadContext::default(),
                )
                .await
                .unwrap();
            assert_eq!(counts, hylla_storage::NodeCounts { total, summarized });
            let issued = storage.node_count_sql.lock().unwrap();
            assert_eq!(issued.len(), 1, "capture the actual aggregate statement");
            assert!(issued[0].starts_with("SELECT COUNT(*), COUNT(enrichment_json), "));
            assert!(!issued[0].contains("CAST(content AS BLOB)"));
        }
        assert_eq!(storage.reader_payload_row_count(), before);
        let context = hylla_storage::ReadContext::default();
        context.cancel();
        let statements = storage.reader_node_count_statement_count();
        let error = by_trait
            .node_counts_with_context(NodeQuery::default(), context)
            .await
            .expect_err("cancelled aggregate");
        assert!(
            matches!(error, hylla_storage::StorageError::Backend(ref source)
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(storage.reader_node_count_statement_count(), statements);
    }

    #[tokio::test]
    async fn node_counts_cancel_while_queued_without_submitting_sql() {
        let storage = store().await;
        let (entered, ready) = tokio::sync::oneshot::channel();
        let entered = std::sync::Mutex::new(Some(entered));
        let (release, released) = std::sync::mpsc::channel();
        let released = std::sync::Mutex::new(released);
        let occupied = storage.clone();
        let holder = tokio::spawn(async move {
            occupied
                .conn
                .with_conn(move |_| {
                    entered.lock().unwrap().take().unwrap().send(()).unwrap();
                    released.lock().unwrap().recv().unwrap();
                    Ok(())
                })
                .await
        });
        ready.await.unwrap();
        let context = hylla_storage::ReadContext::default();
        let by_trait: &dyn hylla_storage::Storage = &storage;
        let pending = by_trait.node_counts_with_context(NodeQuery::default(), context.clone());
        tokio::pin!(pending);
        assert!(
            futures::poll!(&mut pending).is_pending(),
            "aggregate waits on occupied connection"
        );
        context.cancel();
        let outcome = tokio::time::timeout(std::time::Duration::from_secs(2), pending).await;
        release.send(()).unwrap();
        holder.await.unwrap().unwrap();
        let error = outcome
            .expect("queued cancellation completes before writer release")
            .expect_err("queued cancellation");
        assert!(
            matches!(error, hylla_storage::StorageError::Backend(ref source)
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(storage.reader_node_count_statement_count(), 0);
    }

    #[cfg(feature = "read-test-hook")]
    #[tokio::test]
    async fn node_counts_cancel_inside_active_read_and_keep_connection_usable() {
        let storage = store().await;
        let context = hylla_storage::ReadContext::default();
        let cancel = context.clone();
        let active = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed = Arc::clone(&active);
        storage.set_read_test_hook(Some(Arc::new(move |started| {
            if started {
                observed.store(true, Ordering::SeqCst);
                cancel.cancel();
            }
        })));
        let by_trait: &dyn hylla_storage::Storage = &storage;
        let result = by_trait
            .node_counts_with_context(NodeQuery::default(), context)
            .await;
        storage.set_read_test_hook(None);
        assert!(
            active.load(Ordering::SeqCst),
            "the operation actually started"
        );
        assert!(
            matches!(result, Err(hylla_storage::StorageError::Backend(ref source))
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(
            by_trait
                .node_counts_with_context(
                    NodeQuery::default(),
                    hylla_storage::ReadContext::default()
                )
                .await
                .unwrap(),
            hylla_storage::NodeCounts {
                total: 0,
                summarized: 0
            }
        );
    }

    #[tokio::test]
    async fn node_counts_reject_malformed_enrichment_without_loading_payloads() {
        let storage = store().await;
        let artifact = artifact();
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![make_node(&artifact, "aggregate", 1)],
            ))
            .await
            .unwrap();
        let valid = serde_json::json!({
            "algo_provenance": "test", "algo_version": "1", "summary": "",
            "review_due": false, "review_pass": 0, "status": "enrichment_ineligible",
            "last_reviewed_at": null
        });
        let mut records = vec!["{".to_owned(), "null".to_owned(), "[]".to_owned()];
        for (field, value) in [
            ("summary", serde_json::json!(null)),
            ("algo_provenance", serde_json::json!(3)),
            ("algo_version", serde_json::json!(false)),
            ("review_due", serde_json::json!(1)),
            ("review_pass", serde_json::json!(-1)),
            ("review_pass", serde_json::json!(4294967296_u64)),
            ("status", serde_json::json!("unknown")),
            ("last_reviewed_at", serde_json::json!("invalid")),
        ] {
            let mut record = valid.clone();
            record[field] = value;
            records.push(record.to_string());
        }
        for field in [
            "summary",
            "algo_provenance",
            "algo_version",
            "review_due",
            "review_pass",
            "status",
        ] {
            let mut record = valid.clone();
            record.as_object_mut().unwrap().remove(field);
            records.push(record.to_string());
        }
        records.push(
            valid
                .to_string()
                .replacen("{", "{\"summary\":\"duplicate\",", 1),
        );
        for timestamp in [
            serde_json::json!([]),
            serde_json::json!([2024, 60, 12, 34, 56, 123456789, 0, 0]),
            serde_json::json!([2024, 60, 12, 34, 56, 123456789, 0, 0, 0, 0]),
        ] {
            let mut record = valid.clone();
            record["last_reviewed_at"] = timestamp;
            assert!(serde_json::from_value::<Enrichment>(record.clone()).is_err());
            records.push(record.to_string());
        }
        let mut component_cases = Vec::new();
        for (component, candidate) in [
            (0, serde_json::json!(2147483648_u64)),
            (1, serde_json::json!(0)),
            (1, serde_json::json!(367)),
            (2, serde_json::json!(24)),
            (3, serde_json::json!(60)),
            (4, serde_json::json!(60)),
            (5, serde_json::json!(1000000000)),
            (6, serde_json::json!(24)),
            (6, serde_json::json!(-24)),
            (7, serde_json::json!(60)),
            (7, serde_json::json!(-60)),
            (8, serde_json::json!(60)),
            (8, serde_json::json!(-60)),
            (5, serde_json::json!(-1)),
            (2, serde_json::json!(1.5)),
            (3, serde_json::json!("34")),
            (4, serde_json::json!(null)),
        ] {
            let mut record = valid.clone();
            let mut timestamp = serde_json::json!([2024, 60, 12, 34, 56, 123456789, 0, 0, 0]);
            timestamp[component] = candidate;
            record["last_reviewed_at"] = timestamp;
            let decoded = serde_json::from_value::<Enrichment>(record.clone());
            component_cases.push((record.to_string(), decoded.is_ok()));
        }
        let mut non_leap = valid.clone();
        non_leap["last_reviewed_at"] = serde_json::json!([2023, 366, 0, 0, 0, 0, 0, 0, 0]);
        assert!(serde_json::from_value::<Enrichment>(non_leap.clone()).is_err());
        records.push(non_leap.to_string());
        let mut cases: Vec<_> = records.into_iter().map(|json| (json, false)).collect();
        // The payload decoder defines acceptance; boundary-looking values may be valid.
        cases.extend(component_cases);
        for timestamp in [
            serde_json::Value::Null,
            serde_json::json!([1970, 1, 0, 0, 0, 0, 0, 0, 0]),
            serde_json::json!([2024, 366, 23, 59, 59, 999999999, 23, 59, 59]),
            serde_json::json!([2023, 365, 12, 34, 56, 123456789, -23, -59, -59]),
        ] {
            let mut record = valid.clone();
            record["last_reviewed_at"] = timestamp;
            let enrichment: Enrichment =
                serde_json::from_value(record).expect("valid typed control");
            cases.push((serde_json::to_string(&enrichment).unwrap(), true));
        }
        let mut missing_timestamp = valid.clone();
        missing_timestamp
            .as_object_mut()
            .unwrap()
            .remove("last_reviewed_at");
        cases.push((missing_timestamp.to_string(), true));
        let before = storage.reader_payload_row_count();
        for (json, accepted) in cases {
            assert_eq!(serde_json::from_str::<Enrichment>(&json).is_ok(), accepted);
            storage
                .conn
                .with_conn(move |conn| {
                    conn.execute("UPDATE nodes SET enrichment_json = ?", [&json])?;
                    Ok(())
                })
                .await
                .unwrap();
            let by_trait: &dyn hylla_storage::Storage = &storage;
            let result = by_trait
                .node_counts_with_context(
                    NodeQuery::default(),
                    hylla_storage::ReadContext::default(),
                )
                .await;
            if accepted {
                assert_eq!(
                    result.unwrap(),
                    hylla_storage::NodeCounts {
                        total: 1,
                        summarized: 1
                    }
                );
            } else {
                assert!(
                    matches!(result, Err(hylla_storage::StorageError::Backend(ref source))
                    if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::CorruptRow(_))))
                );
            }
        }
        assert_eq!(storage.reader_payload_row_count(), before);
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
            let (sql, params) = SqliteStorage::work_card_facts_query(&scope, at);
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
                    let actual = statement
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(0)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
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
                        node_id: node.core.id,
                        version_start: pin,
                        validation_content: serde_json::json!({"column":"stale","pinned":true})
                            .to_string(),
                        recipients: vec![],
                    }]
                )
                .await
                .expect("publish stale fixture")
        );
        let ready = storage
            .work_card_facts(&scope, pin)
            .await
            .expect("ready facts");
        assert_eq!(ready[0].column.as_deref(), Some("stale"));
        storage
            .conn
            .execute_batch("UPDATE work_addressed_projection_state SET validated_generation=NULL;")
            .await
            .expect("invalidate projection");
        let fallback = storage
            .work_card_facts(&scope, pin)
            .await
            .expect("fallback facts");
        assert_eq!(fallback[0].column.as_deref(), Some("actual"));
        assert!(!fallback[0].pinned);
    }

    #[test]
    fn bulk_cursor_rejects_malformed_identity_json() {
        let read = KeysetRead {
            projection: NODE_COLUMNS,
            table: "nodes",
            clauses: vec!["node_id IN (SELECT value FROM json_each(?))".into()],
            params: vec![Value::Text("{".into())],
            keys: vec!["node_id", "version_start"],
        };
        assert!(matches!(
            read.chunk_sql(Some(&[Value::Text("cursor".into()), Value::Integer(1)]), 8),
            Err(SqliteError::Json(_))
        ));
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
        read.clauses
            .push("node_id IN (SELECT value FROM json_each(?))".into());
        read.params.push(Value::Text(
            serde_json::to_string(std::slice::from_ref(&id)).expect("ids"),
        ));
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
        let mut read = edge_keyset_read(&EdgeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::At(Snapshot::committed(2).expect("pin"))),
            ..Default::default()
        });
        read.clauses
            .push("to_id IN (SELECT value FROM json_each(?))".into());
        read.params
            .push(Value::Text("[\"target-a\",\"target-b\"]".into()));
        read.table = "edges INDEXED BY idx_edges_into";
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
        let (count, steps) = storage
            .conn
            .with_read(move |conn| {
                let mut after = None;
                let mut count = 0;
                let mut steps = 0;
                loop {
                    let (sql, params) = read.chunk_sql(after.as_deref(), 256)?;
                    let mut statement = conn.prepare(&sql)?;
                    let key_start = statement.column_count() - read.keys.len();
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    let mut chunk = 0;
                    while let Some(row) = rows.next()? {
                        let _edge = row_to_edge(row)?;
                        after = Some(
                            (0..read.keys.len())
                                .map(|i| row.get::<_, Value>(key_start + i))
                                .collect::<Result<Vec<_>, _>>()?,
                        );
                        count += 1;
                        chunk += 1;
                    }
                    drop(rows);
                    steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                    if chunk < 256 {
                        break;
                    }
                }
                Ok((count, steps))
            })
            .await
            .expect("drain");
        assert_eq!(count, 4096);
        assert!(
            steps < 1_000_000,
            "bulk incoming drain used {steps} VM steps"
        );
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
        read.clauses
            .push("node_id IN (SELECT value FROM json_each(?))".into());
        read.params
            .push(Value::Text(serde_json::to_string(&ids).expect("ids")));
        let (count, steps) = storage
            .conn
            .with_read(move |conn| {
                let mut after = None;
                let mut count = 0;
                let mut steps = 0;
                loop {
                    let (sql, params) = read.chunk_sql(after.as_deref(), 256)?;
                    let mut statement = conn.prepare(&sql)?;
                    let key_start = statement.column_count() - read.keys.len();
                    let mut rows = statement.query(rusqlite::params_from_iter(params.iter()))?;
                    let mut chunk = 0;
                    while let Some(row) = rows.next()? {
                        let _node = row_to_node(row)?;
                        after = Some(vec![row.get::<_, Value>(key_start)?]);
                        count += 1;
                        chunk += 1;
                    }
                    drop(rows);
                    steps += statement.get_status(rusqlite::StatementStatus::VmStep);
                    if chunk < 256 {
                        break;
                    }
                }
                Ok((count, steps))
            })
            .await
            .expect("drain");
        assert_eq!(count, 8192);
        assert!(steps < 1_000_000, "bulk node drain used {steps} VM steps");
    }

    #[tokio::test]
    async fn board_activity_self_join_materializes_its_edge_relation() {
        let storage = store().await;
        let scope = Scope::Artifact(artifact());
        let (sql, params) =
            SqliteStorage::work_card_facts_query(&scope, Snapshot::committed(2).expect("pin"));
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
            plan.iter().any(|step| step == "MATERIALIZE e"),
            "edge self-join must share one materialized temporal relation: {plan:?}"
        );
        assert!(
            plan.iter().any(|step| step.contains("answer")
                && step.contains("AUTOMATIC")
                && step.contains("INDEX")),
            "answer self-join must seek the materialized relation: {plan:?}"
        );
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
        let (sql, params) = SqliteStorage::work_card_facts_query(&scope, at);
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
            .work_card_facts(&scope, at)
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

    #[tokio::test]
    async fn context_node_ids_through_the_trait_project_only_ids_and_cancel_between_chunks() {
        use futures::TryStreamExt;

        let storage = store().await;
        let artifact = artifact();
        let mut nodes = make_many_nodes(&artifact, 513, 1);
        let payload = "nonempty payload ".repeat(1024);
        for node in &mut nodes {
            node.core.content = Some(payload.clone());
        }
        let mut expected: Vec<_> = nodes.iter().map(|node| node.core.id.clone()).collect();
        expected.sort();
        apply(
            &storage,
            make_changeset(Scope::Artifact(artifact.clone()), nodes),
        )
        .await;
        let q = NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        };
        let by_trait: &dyn hylla_storage::Storage = &storage;
        let before = storage.reader_payload_row_count();
        let _ = take_issued_statements();

        let ids: Vec<_> = by_trait
            .node_ids_with_context(q.clone(), hylla_storage::ReadContext::default())
            .try_collect()
            .await
            .expect("accepted context drains every ID");
        assert_eq!(ids, expected, "no missing, duplicate or out-of-order IDs");
        let issued = take_issued_statements();
        assert_eq!(issued.len(), 3, "513 IDs require two resumed chunks");
        for (index, sql) in issued.iter().enumerate() {
            let projection = sql
                .strip_prefix("SELECT ")
                .and_then(|statement| statement.split_once(" FROM "))
                .expect("a SELECT over one table")
                .0;
            assert_eq!(
                projection, "node_id, node_id",
                "chunk {index}: ID and cursor only"
            );
            assert_eq!(
                sql.contains("(node_id) > (?)"),
                index > 0,
                "only resumed chunks carry the cursor predicate"
            );
        }
        assert_eq!(
            storage.reader_payload_row_count(),
            before,
            "no payload hydration"
        );

        let context = hylla_storage::ReadContext::default();
        let mut stream = by_trait.node_ids_with_context(q, context.clone());
        for expected_id in &expected[..256] {
            assert_eq!(
                stream.try_next().await.expect("first chunk").as_ref(),
                Some(expected_id)
            );
        }
        assert_eq!(
            take_issued_statements().len(),
            1,
            "cancel at a real chunk boundary"
        );
        context.cancel();
        let error = stream
            .try_next()
            .await
            .expect_err("cancellation must be an error, not silent end-of-stream");
        assert!(
            matches!(
                error,
                hylla_storage::StorageError::Backend(ref source)
                    if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled))
            ),
            "expected typed cancellation, got {error:?}"
        );
        assert!(
            take_issued_statements().is_empty(),
            "cancelled read issues no later SQL"
        );
        assert_eq!(
            storage.reader_payload_row_count(),
            before,
            "cancelled read hydrates no payload"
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

    /// The structural-only label (DL-320 item 4) round-trips on a node through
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
        let mut request = make_node(&artifact, "request", 1);
        request.core.kind = "work.question".into();
        request.core.content =
            Some(serde_json::json!({"settings_approval": {"state": "request"}}).to_string());
        let mut ordinary = make_node(&artifact, "ordinary", 1);
        ordinary.core.kind = "work.question".into();
        ordinary.core.content = Some("{}".into());
        let mut impostor = make_node(&artifact, "not-a-question", 1);
        impostor.core.content = request.core.content.clone();
        apply(
            &storage,
            make_changeset(scope.clone(), vec![request.clone(), ordinary, impostor]),
        )
        .await;
        let mut foreign_artifact = artifact.clone();
        foreign_artifact.branch = "other".into();
        let mut foreign = make_node(&foreign_artifact, "foreign-request", 1);
        foreign.core.kind = "work.question".into();
        foreign.core.content = request.core.content.clone();
        apply(
            &storage,
            make_changeset(Scope::Artifact(foreign_artifact), vec![foreign]),
        )
        .await;
        let mut unrelated = edge_between(&artifact, "ordinary", "request", 1);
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
        assert_eq!(ids, vec![request.core.id.clone()]);
        assert_eq!(storage.reader_payload_row_count(), before);
        let mut later = make_node(&artifact, "later-request", 2);
        later.core.kind = "work.question".into();
        later.core.content = request.core.content.clone();
        apply(&storage, make_changeset(scope.clone(), vec![later.clone()])).await;
        let before = storage.reader_payload_row_count();
        let old: Vec<_> = port
            .work_pending_request_ids(scope.clone(), Snapshot::new(1))
            .try_collect()
            .await
            .expect("old pin");
        assert_eq!(old, vec![request.core.id.clone()]);
        let current: Vec<_> = port
            .work_pending_request_ids(scope, Snapshot::new(2))
            .try_collect()
            .await
            .expect("later pin");
        let mut expected = vec![request.core.id.clone(), later.core.id.clone()];
        expected.sort();
        assert_eq!(current, expected);
        assert_eq!(storage.reader_payload_row_count(), before);
        let mut answer = edge_between(&artifact, "ordinary", "request", 2);
        answer.relation_kind = Some("answers".into());
        answer.version = answer
            .version
            .close(Snapshot::new(3))
            .expect("answer closes");
        let mut changes = make_changeset(Scope::Artifact(artifact.clone()), Vec::new());
        changes.edges.push(answer);
        apply(&storage, changes).await;
        let mut foreign_answer = edge_between(&artifact, "ordinary", "later-request", 1);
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
        let facts = storage
            .work_card_facts(&scope, Snapshot::new(1))
            .await
            .expect("text facts");
        let port: &dyn hylla_storage::Storage = &storage;
        let forwarded = port
            .work_card_facts(&scope, Snapshot::new(1))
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
            port.work_card_facts(&Scope::Corpus, Snapshot::new(1))
                .await
                .expect("wrong facts scope")
                .is_empty()
        );
        for (pin, latest) in [(2, 2), (3, 3), (4, 2)] {
            let pinned = port
                .work_card_facts(&scope, Snapshot::new(pin))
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
            assert!(matches!(
                storage.work_card_facts(&scope, Snapshot::new(1)).await,
                Err(SqliteError::CorruptRow(_))
            ));
        }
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
            .work_card_facts(&scope, Snapshot::new(1))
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
