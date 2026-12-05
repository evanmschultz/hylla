//! What changed on a board after a cursor, for one reader: backs
//! [`hylla_storage::Storage::work_changes_since`] on both board-file formats.
//!
//! Every statement runs in one read snapshot, the high-water mark first, so
//! the mark covers every row the read can see. Each statement seeks a range of
//! one of the opened or closed indexes, or the Compact receipt table's
//! (recipient, number) index, so its cost follows the rows above the cursor
//! and not the board's size. Only receipt rows for the reader, and receipts
//! that cannot be read, are mapped with their payload.

use std::num::NonZeroU32;
use std::sync::Arc;

use hylla_model::{Scope, Snapshot};
use hylla_storage::{BoardFormat, WorkChange, WorkChanges, WorkReceiptStage};
use rusqlite::{Connection, Row, Statement};

use crate::conn::ReadSteps;
use crate::reads::{count_payload, parse_node_id, row_to_work_receipt, scope_high_water};
use crate::text::blob_text;
use crate::window::{Layout, PerLayout, in_layout, per_layout};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// The kinds a board item can be. Only their opened versions carry routing.
const ADDRESSABLE_KINDS: &str = "('work.card','work.comment','work.question','work.answer')";

/// Whether an item version names a recipient in `?5`, or has routing the
/// decoder must see: the predicate the full addressed read uses, so the two
/// answer alike on every stored row.
const ADDRESSED_BY_JSON: &str = "CASE WHEN json_valid(nodes.content) THEN (\
    EXISTS (SELECT 1 FROM json_each(nodes.content, '$.to') addressed \
            JOIN json_each(?5) recipient ON addressed.value = recipient.value) \
    OR (json_extract(nodes.content, '$.change.action') = 'recipients' \
        AND EXISTS (SELECT 1 FROM json_each(nodes.content, '$.change.added') added \
                    JOIN json_each(?5) recipient ON added.value = recipient.value)) \
    OR json_type(nodes.content, '$.author') IS NOT 'text' \
    OR (json_type(nodes.content, '$.to') IS NOT NULL AND json_type(nodes.content, '$.to') != 'array')\
    ) ELSE 1 END";

/// The same answer from the Legacy addressed projection while it is complete:
/// one primary-key probe per recipient.
const ADDRESSED_READY: &str = "EXISTS (SELECT 1 FROM work_addressed_projection_state state \
    WHERE state.scope_kind = nodes.scope_kind AND state.artifact_id = nodes.artifact_id \
    AND state.branch = nodes.branch AND state.validated_generation = state.generation)";

const ADDRESSED_BY_ROUTE: &str = "EXISTS (SELECT 1 FROM work_addressed_routes route \
    JOIN json_each(?5) recipient ON recipient.value = route.recipient \
    WHERE route.scope_kind = nodes.scope_kind AND route.artifact_id = nodes.artifact_id \
    AND route.branch = nodes.branch AND route.node_id = nodes.node_id \
    AND route.snapshot_start = nodes.snapshot_start)";

/// The recipient a receipt node's own record names, or NULL when it names none
/// a reader could trust.
const RECIPIENT_BY_JSON: &str = "CASE WHEN json_valid(nodes.content) \
    AND json_type(nodes.content, '$.receipt.to') = 'text' \
    AND length(json_extract(nodes.content, '$.receipt.to')) > 0 \
    THEN json_extract(nodes.content, '$.receipt.to') END";

const RECEIPTS_READY: &str = "EXISTS (SELECT 1 FROM work_receipt_projection_state state \
    WHERE state.scope_kind = nodes.scope_kind AND state.artifact_id = nodes.artifact_id \
    AND state.branch = nodes.branch AND state.validated_generation = state.generation)";

const RECIPIENT_BY_ROUTE: &str = "(SELECT route.recipient FROM work_receipt_routes route \
    WHERE route.scope_kind = nodes.scope_kind AND route.artifact_id = nodes.artifact_id \
    AND route.branch = nodes.branch AND route.node_id = nodes.node_id \
    AND route.snapshot_start = nodes.snapshot_start)";

/// Every statement the read runs, in the order it runs them. Each binds `?1`
/// to `?3` as the scope, `?4` the cursor, `?5` the recipients as a JSON list
/// and `?6` the most rows it may return.
struct Statements {
    nodes_opened: String,
    nodes_closed: String,
    edges_opened: String,
    edges_closed: String,
    receipt_nodes: String,
    receipt_edges_without_node: String,
    compact_receipts: Option<&'static str>,
}

/// Columns of `nodes_opened`: id, kind, number, addressed.
fn nodes_opened_sql(addressed: &str) -> String {
    format!(
        "SELECT node_id, CAST(kind AS BLOB), snapshot_start, \
         CASE WHEN kind IN {ADDRESSABLE_KINDS} THEN ({addressed}) ELSE 0 END \
         FROM nodes INDEXED BY idx_nodes_opened \
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_start > ?4 \
         AND kind != 'work.receipt' \
         ORDER BY snapshot_start, node_id LIMIT ?6"
    )
}

pub(crate) const NODES_CLOSED_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT node_id, CAST(kind AS BLOB), snapshot_end, 0 \
    FROM nodes INDEXED BY idx_nodes_closed \
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 \
    AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end > ?4 \
    AND kind != 'work.receipt' \
    ORDER BY snapshot_end, node_id LIMIT ?6"
));

pub(crate) fn edges_sql(layout: Layout, index: &str, column: &str) -> String {
    let open_guard = if column == "snapshot_end" {
        in_layout!(layout, |w| concat!(
            "AND ",
            w::closed!(),
            " AND ",
            w::not_open_end!(),
            " "
        ))
    } else {
        ""
    };
    format!(
        "SELECT from_id, to_id, relation_kind, {column} FROM edges INDEXED BY {index} \
         WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 {open_guard}\
         AND {column} > ?4 AND relation_kind != 'receipt_of' \
         ORDER BY {column}, from_id, to_id, relation_kind LIMIT ?6"
    )
}

/// Columns: receipt id, number, item (NULL without its edge), recipient (NULL
/// when unreadable), stage, time. A row for another recipient is left out in
/// SQL; a row that cannot be read is kept whoever it is for.
fn receipt_nodes_sql(recipient: &str) -> String {
    format!(
        "SELECT node_id, snapshot_start, item, recipient, stage, at FROM ( \
           SELECT nodes.node_id AS node_id, nodes.snapshot_start AS snapshot_start, \
             (SELECT edge.to_id FROM edges edge \
               WHERE edge.scope_kind = nodes.scope_kind AND edge.artifact_id = nodes.artifact_id \
               AND edge.branch = nodes.branch AND edge.from_id = nodes.node_id \
               AND edge.relation_kind = 'receipt_of' AND edge.snapshot_start = nodes.snapshot_start \
               ORDER BY edge.to_id LIMIT 1) AS item, \
             ({recipient}) AS recipient, \
             CASE WHEN json_valid(nodes.content) \
               AND json_type(nodes.content, '$.receipt.stage') = 'text' \
               THEN json_extract(nodes.content, '$.receipt.stage') END AS stage, \
             CASE WHEN json_valid(nodes.content) \
               AND json_type(nodes.content, '$.receipt.at') = 'text' \
               AND length(json_extract(nodes.content, '$.receipt.at')) > 0 \
               THEN json_extract(nodes.content, '$.receipt.at') END AS at \
           FROM nodes INDEXED BY idx_nodes_opened \
           WHERE nodes.scope_kind = ?1 AND nodes.artifact_id = ?2 AND nodes.branch = ?3 \
           AND nodes.snapshot_start > ?4 AND nodes.kind = 'work.receipt') \
         WHERE item IS NULL OR recipient IS NULL OR at IS NULL OR stage IS NULL \
           OR stage NOT IN ('delivered', 'received', 'pushed') \
           OR recipient IN (SELECT value FROM json_each(?5)) \
         ORDER BY snapshot_start, node_id LIMIT ?6"
    )
}

/// A `receipt_of` edge whose source is no receipt node opened with it: the
/// full read's decoder refuses that, so the reader must do it.
const RECEIPT_EDGES_WITHOUT_NODE_SQL: &str = "SELECT from_id, snapshot_start \
    FROM edges INDEXED BY idx_edges_opened \
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND snapshot_start > ?4 \
    AND relation_kind = 'receipt_of' \
    AND NOT EXISTS (SELECT 1 FROM nodes source WHERE source.scope_kind = edges.scope_kind \
        AND source.artifact_id = edges.artifact_id AND source.branch = edges.branch \
        AND source.node_id = edges.from_id AND source.snapshot_start = edges.snapshot_start \
        AND source.kind = 'work.receipt') \
    ORDER BY snapshot_start, from_id LIMIT ?6";

/// The Compact receipt table's rows for the reader above the cursor. The
/// table holds one board, so the scope is not a column and `?1` to `?3` go
/// unused.
const COMPACT_RECEIPTS_SQL: &str = "SELECT item, recipient, delivered_at, received_at, pushed_at, seq \
    FROM work_receipts INDEXED BY idx_work_receipts_recipient_seq \
    WHERE recipient IN (SELECT value FROM json_each(?5)) AND seq > ?4 \
    ORDER BY seq, item, recipient LIMIT ?6";

impl Statements {
    fn new(layout: Layout, format: BoardFormat, projections: bool) -> Self {
        let (addressed, recipient) = if projections {
            (
                format!(
                    "CASE WHEN NOT json_valid(nodes.content) THEN 1 \
                     WHEN {ADDRESSED_READY} THEN {ADDRESSED_BY_ROUTE} ELSE {ADDRESSED_BY_JSON} END"
                ),
                format!(
                    "CASE WHEN {RECEIPTS_READY} THEN {RECIPIENT_BY_ROUTE} ELSE {RECIPIENT_BY_JSON} END"
                ),
            )
        } else {
            (ADDRESSED_BY_JSON.to_owned(), RECIPIENT_BY_JSON.to_owned())
        };
        Self {
            nodes_opened: nodes_opened_sql(&addressed),
            nodes_closed: NODES_CLOSED_SQL.get(layout).to_owned(),
            edges_opened: edges_sql(layout, "idx_edges_opened", "snapshot_start"),
            edges_closed: edges_sql(layout, "idx_edges_closed", "snapshot_end"),
            receipt_nodes: receipt_nodes_sql(&recipient),
            receipt_edges_without_node: RECEIPT_EDGES_WITHOUT_NODE_SQL.to_owned(),
            compact_receipts: (format == BoardFormat::Compact).then_some(COMPACT_RECEIPTS_SQL),
        }
    }
}

/// The values every statement binds.
struct Bound {
    scope_kind: &'static str,
    artifact_id: String,
    branch: String,
    since: i64,
    recipients: String,
    rows: i64,
}

impl SqliteStorage {
    /// Backs [`hylla_storage::Storage::work_changes_since`].
    ///
    /// # Errors
    /// [`SqliteError::BoardFormatUnread`] before a schema open read the
    /// format; [`SqliteError::NotBuiltForLean`] on a Lean file;
    /// [`SqliteError::WorkReceiptsNeedArtifactScope`] for the corpus
    /// scope of a Compact file; a corrupt stored row; storage failure.
    pub async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: Snapshot,
        limit: NonZeroU32,
    ) -> Result<WorkChanges, SqliteError> {
        let layout = self.layout();
        let format = self.board_format().ok_or(SqliteError::BoardFormatUnread)?;
        self.refuse_on_lean("the changes since a write")?;
        if format == BoardFormat::Compact && matches!(scope, Scope::Corpus) {
            return Err(SqliteError::WorkReceiptsNeedArtifactScope);
        }
        let projections = format == BoardFormat::Legacy
            && self
                .work_projection_schema
                .load(std::sync::atomic::Ordering::Acquire);
        let statements = Arc::new(Statements::new(layout, format, projections));
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let limit = usize::try_from(limit.get()).unwrap_or(usize::MAX);
        let bound = Arc::new(Bound {
            scope_kind,
            artifact_id: artifact_id.to_owned(),
            branch: branch.to_owned(),
            since: since.value(),
            recipients: serde_json::to_string(recipients)?,
            rows: i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1),
        });
        let steps = self.conn.read_steps();
        let payload_rows = Arc::clone(&self.reader_payload_rows);
        let high_water = Arc::clone(&self.reader_high_water_queries);
        self.conn
            .with_read(move |conn| {
                let upto = scope_high_water(
                    conn,
                    bound.scope_kind,
                    &bound.artifact_id,
                    &bound.branch,
                    format,
                    Some(&high_water),
                )?;
                let mut read = Read {
                    conn,
                    bound: &bound,
                    steps: &steps,
                    changes: Vec::new(),
                    limit,
                };
                let overflow = read.all(&statements, &payload_rows)?;
                let mut changes = read.changes;
                if overflow {
                    changes.clear();
                } else {
                    changes.sort_by(|a, b| order_key(a).cmp(&order_key(b)));
                }
                Ok(WorkChanges {
                    upto,
                    changes,
                    overflow,
                })
            })
            .await
    }
}

struct Read<'a> {
    conn: &'a Connection,
    bound: &'a Bound,
    steps: &'a ReadSteps,
    changes: Vec<WorkChange>,
    limit: usize,
}

impl Read<'_> {
    /// Runs every statement, stopping once more than `limit` changes are held.
    /// Returns whether it stopped for that.
    fn all(
        &mut self,
        statements: &Statements,
        payload_rows: &std::sync::atomic::AtomicU64,
    ) -> Result<bool, SqliteError> {
        for (sql, closed) in [
            (&statements.nodes_opened, false),
            (&statements.nodes_closed, true),
        ] {
            self.each(sql, |row, out| {
                out.push(WorkChange::Node {
                    id: parse_node_id(&row.get::<_, String>(0)?)?,
                    kind: blob_text(row, 1, "kind")?.unwrap_or_default(),
                    seq: Snapshot::new(row.get(2)?),
                    closed,
                    addressed: row.get::<_, i64>(3)? != 0,
                });
                Ok(())
            })?;
            if self.over() {
                return Ok(true);
            }
        }
        for (sql, closed) in [
            (&statements.edges_opened, false),
            (&statements.edges_closed, true),
        ] {
            self.each(sql, |row, out| {
                let relation: String = row.get(2)?;
                out.push(WorkChange::Edge {
                    from: parse_node_id(&row.get::<_, String>(0)?)?,
                    to: parse_node_id(&row.get::<_, String>(1)?)?,
                    relation: (!relation.is_empty()).then_some(relation),
                    seq: Snapshot::new(row.get(3)?),
                    closed,
                });
                Ok(())
            })?;
            if self.over() {
                return Ok(true);
            }
        }
        self.each(&statements.receipt_nodes, |row, out| {
            count_payload(payload_rows);
            out.push(receipt_node_change(row)?);
            Ok(())
        })?;
        if self.over() {
            return Ok(true);
        }
        self.each(&statements.receipt_edges_without_node, |row, out| {
            out.push(WorkChange::Unreadable {
                id: parse_node_id(&row.get::<_, String>(0)?)?,
                seq: Snapshot::new(row.get(1)?),
            });
            Ok(())
        })?;
        if self.over() {
            return Ok(true);
        }
        if let Some(sql) = statements.compact_receipts {
            self.each(sql, |row, out| {
                count_payload(payload_rows);
                let receipt = row_to_work_receipt(row)?;
                for (stage, at) in [
                    (WorkReceiptStage::Delivered, receipt.delivered_at),
                    (WorkReceiptStage::Received, receipt.received_at),
                    (WorkReceiptStage::Pushed, receipt.pushed_at),
                ] {
                    if let Some(at) = at {
                        out.push(WorkChange::Receipt {
                            item: receipt.item.clone(),
                            recipient: receipt.recipient.clone(),
                            stage,
                            at,
                            seq: receipt.seq,
                        });
                    }
                }
                Ok(())
            })?;
        }
        Ok(self.over())
    }

    fn over(&self) -> bool {
        self.changes.len() > self.limit
    }

    /// Runs one statement and maps each row into the held changes.
    fn each(
        &mut self,
        sql: &str,
        mut map: impl FnMut(&Row<'_>, &mut Vec<WorkChange>) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        let conn = self.conn;
        let mut statement = conn.prepare_cached(sql)?;
        // A cached statement keeps its step count from earlier runs.
        statement.reset_status(rusqlite::StatementStatus::VmStep);
        let result = self.rows(&mut statement, &mut map);
        self.steps.add(&statement);
        result
    }

    fn rows(
        &mut self,
        statement: &mut Statement<'_>,
        map: &mut impl FnMut(&Row<'_>, &mut Vec<WorkChange>) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        let bound = self.bound;
        let mut rows = statement.query((
            bound.scope_kind,
            bound.artifact_id.as_str(),
            bound.branch.as_str(),
            bound.since,
            bound.recipients.as_str(),
            bound.rows,
        ))?;
        while let Some(row) = rows.next()? {
            map(row, &mut self.changes)?;
        }
        Ok(())
    }
}

/// A receipt node row as its change: its stage, or unreadable when any part
/// the reader needs is missing or not a stage.
fn receipt_node_change(row: &Row<'_>) -> Result<WorkChange, SqliteError> {
    let id = parse_node_id(&row.get::<_, String>(0)?)?;
    let seq = Snapshot::new(row.get(1)?);
    let item: Option<String> = row.get(2)?;
    let recipient: Option<String> = row.get(3)?;
    let stage = match row.get::<_, Option<String>>(4)?.as_deref() {
        Some("delivered") => Some(WorkReceiptStage::Delivered),
        Some("received") => Some(WorkReceiptStage::Received),
        Some("pushed") => Some(WorkReceiptStage::Pushed),
        _ => None,
    };
    let at: Option<String> = row.get(5)?;
    let (Some(item), Some(recipient), Some(stage), Some(at)) = (item, recipient, stage, at) else {
        return Ok(WorkChange::Unreadable { id, seq });
    };
    let Ok(item) = parse_node_id(&item) else {
        return Ok(WorkChange::Unreadable { id, seq });
    };
    Ok(WorkChange::Receipt {
        item,
        recipient,
        stage,
        at,
        seq,
    })
}

/// (number, variant, ids): one total order, so two reads of the same rows
/// return the same list.
fn order_key(change: &WorkChange) -> (Snapshot, u8, &str, &str, &str, u8) {
    match change {
        WorkChange::Node {
            id,
            kind,
            seq,
            closed,
            ..
        } => (*seq, 0, id.as_str(), kind.as_str(), "", u8::from(*closed)),
        WorkChange::Edge {
            from,
            to,
            relation,
            seq,
            closed,
        } => (
            *seq,
            1,
            from.as_str(),
            to.as_str(),
            relation.as_deref().unwrap_or(""),
            u8::from(*closed),
        ),
        WorkChange::Receipt {
            item,
            recipient,
            stage,
            seq,
            ..
        } => (
            *seq,
            2,
            item.as_str(),
            recipient.as_str(),
            "",
            match stage {
                WorkReceiptStage::Delivered => 0,
                WorkReceiptStage::Received => 1,
                WorkReceiptStage::Pushed => 2,
            },
        ),
        WorkChange::Unreadable { id, seq } => (*seq, 3, id.as_str(), "", "", 0),
    }
}
