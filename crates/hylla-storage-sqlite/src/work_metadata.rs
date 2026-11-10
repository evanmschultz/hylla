//! Work-only current state. Graph clocks and metadata revisions are separate.

use hylla_model::Scope;
use hylla_storage::{
    WorkCurrentMetadata, WorkNoticeMetadata, WorkNoticeMutation, WorkReceiptMetadata,
    WorkReceiptMetadataWrite, WorkReceiptStage,
};
use rusqlite::{Connection, TransactionBehavior};

use crate::{SqliteError, SqliteStorage, scope_columns};

fn corrupt(reason: impl Into<String>) -> SqliteError {
    SqliteError::CorruptRow(reason.into())
}

fn node_id(value: String) -> Result<hylla_model::NodeId, SqliteError> {
    serde_json::from_value(serde_json::Value::String(value)).map_err(|e| corrupt(e.to_string()))
}

fn checked_receipt(row: &WorkReceiptMetadata) -> Result<(), SqliteError> {
    let invalid = |reason: &str| corrupt(format!("receipt {}: {reason}", row.id));
    hylla_storage::validate_work_embedding_uuid(&row.uuid).map_err(|e| invalid(&e.to_string()))?;
    if row.recipient.trim().is_empty()
        || row.recipient.trim() != row.recipient
        || row.recipient.chars().any(char::is_control)
    {
        return Err(invalid("invalid metadata recipient"));
    }
    let part = |value: &str| {
        value
            .replace('%', "%25")
            .replace('/', "%2F")
            .replace('.', "%2E")
    };
    let expected = format!(
        "hylla.work@main/receipt/{}.{}.{}",
        part(row.item.as_str()),
        part(&row.recipient),
        part(row.stage.as_str())
    );
    if row.id.as_str() != expected {
        return Err(invalid(
            "metadata receipt identity differs from item, recipient or stage",
        ));
    }
    if row
        .author_id
        .as_ref()
        .is_some_and(|id| id.trim().is_empty())
    {
        return Err(invalid("empty metadata author id"));
    }
    if !hylla_model::is_rfc3339_timestamp(&row.at) || row.uuid.trim().is_empty() {
        return Err(invalid("missing metadata receipt timestamp or UUID"));
    }
    Ok(())
}

fn checked_notice(row: &WorkNoticeMetadata) -> Result<(), SqliteError> {
    hylla_storage::validate_work_embedding_uuid(&row.uuid).map_err(|e| corrupt(e.to_string()))?;
    hylla_storage::validate_work_embedding_uuid(&row.key).map_err(|e| corrupt(e.to_string()))?;
    let record = row
        .record
        .as_object()
        .ok_or_else(|| corrupt("notice record is not an object"))?;
    let fields = [
        "source",
        "agent",
        "kind",
        "tab_id",
        "leaf_id",
        "session",
        "shell_pid",
        "title",
        "question_id",
        "origin",
        "at",
        "read",
    ];
    if record.keys().any(|key| !fields.contains(&key.as_str())) {
        return Err(corrupt("notice record has unknown fields"));
    }
    let text = |key: &str| {
        record
            .get(key)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| corrupt(format!("notice has invalid {key}")))
    };
    if !matches!(text("source")?, "terminal" | "local") || text("agent")?.trim().is_empty() {
        return Err(corrupt("notice has invalid source or agent"));
    }
    let board = match text("kind")? {
        "question" | "comment" => true,
        "attention" | "finished" | "error" | "command" => false,
        _ => return Err(corrupt("notice has invalid kind")),
    };
    for field in ["tab_id", "leaf_id", "session", "shell_pid"] {
        match record.get(field) {
            None | Some(serde_json::Value::Null) if matches!(field, "session" | "shell_pid") => {}
            Some(value) if value.as_u64().is_some_and(|n| u32::try_from(n).is_ok()) => {}
            _ => return Err(corrupt(format!("notice has invalid {field}"))),
        }
    }
    for field in ["title", "question_id", "origin"] {
        match record.get(field) {
            None | Some(serde_json::Value::Null) => {}
            Some(serde_json::Value::String(value)) if !value.trim().is_empty() => {}
            _ => return Err(corrupt(format!("notice has invalid {field}"))),
        }
    }
    let target = record
        .get("question_id")
        .is_some_and(serde_json::Value::is_string);
    if target != board
        || !hylla_model::is_rfc3339_timestamp(text("at")?)
        || !record
            .get("read")
            .is_some_and(serde_json::Value::is_boolean)
    {
        return Err(corrupt(
            "notice has invalid target, timestamp or read state",
        ));
    }
    Ok(())
}

fn insert_receipt(
    conn: &Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
    row: &WorkReceiptMetadata,
) -> Result<bool, SqliteError> {
    checked_receipt(row)?;
    Ok(conn.execute("INSERT INTO work_current_receipts(scope_kind,artifact_id,branch,id,uuid,item,recipient,stage,author_id,at) VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,item,recipient,stage) DO NOTHING", rusqlite::params![kind,artifact,branch,row.id.as_str(),row.uuid.to_string(),row.item.as_str(),row.recipient,row.stage.as_str(),row.author_id,row.at])? != 0)
}

fn receipt_rows(
    conn: &Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
) -> Result<Vec<WorkReceiptMetadata>, SqliteError> {
    let mut stmt = conn.prepare("SELECT id,uuid,item,recipient,stage,author_id,at FROM work_current_receipts WHERE scope_kind=? AND artifact_id=? AND branch=? ORDER BY at,id")?;
    let mut rows = stmt.query((kind, artifact, branch))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let stage: String = row.get(4)?;
        let uuid: String = row.get(1)?;
        let receipt = WorkReceiptMetadata {
            id: node_id(row.get::<_, String>(0)?)?,
            uuid,
            item: node_id(row.get::<_, String>(2)?)?,
            recipient: row.get(3)?,
            stage: match stage.as_str() {
                "delivered" => WorkReceiptStage::Delivered,
                "received" => WorkReceiptStage::Received,
                "pushed" => WorkReceiptStage::Pushed,
                _ => return Err(corrupt("unknown receipt stage")),
            },
            author_id: row.get(5)?,
            at: row.get(6)?,
        };
        checked_receipt(&receipt)?;
        out.push(receipt);
    }
    Ok(out)
}

fn bump(conn: &Connection, kind: &str, artifact: &str, branch: &str) -> Result<(), SqliteError> {
    if conn.execute("UPDATE work_current_metadata SET revision=revision+1 WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1", (kind,artifact,branch))? != 1 {
        return Err(corrupt("current Work metadata scope is not initialized"));
    }
    Ok(())
}

pub(crate) fn prune_closed_targets(
    conn: &Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
    ids: &[hylla_model::NodeId],
) -> Result<(), SqliteError> {
    if prune_closed_targets_changed(conn, kind, artifact, branch, ids)? {
        bump(conn, kind, artifact, branch)?;
    }
    Ok(())
}

pub(crate) fn prune_closed_targets_changed(
    conn: &Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
    ids: &[hylla_model::NodeId],
) -> Result<bool, SqliteError> {
    if ids.is_empty() {
        return Ok(false);
    }
    let ids = serde_json::to_string(ids).map_err(|e| corrupt(e.to_string()))?;
    let removed = conn.execute("DELETE FROM work_current_receipts WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND item IN (SELECT value FROM json_each(?4)) AND NOT EXISTS(SELECT 1 FROM nodes n WHERE n.scope_kind=?1 AND n.artifact_id=?2 AND n.branch=?3 AND n.node_id=work_current_receipts.item AND n.version_end IS NULL)", (kind,artifact,branch,ids))?;
    Ok(removed != 0)
}

fn validate_legacy_receipt_windows(conn: &Connection) -> Result<(), SqliteError> {
    let mut stmt = conn.prepare(
        "SELECT e.rowid,e.version_start,e.version_end,n.version_start,n.version_end,n.kind,n.content,e.from_id
         FROM edges e LEFT JOIN nodes n ON n.scope_kind=e.scope_kind
           AND n.artifact_id=e.artifact_id AND n.branch=e.branch AND n.node_id=e.from_id
           AND (n.version_end IS NULL OR n.version_end>e.version_start)
           AND (e.version_end IS NULL OR n.version_start<e.version_end)
         WHERE e.scope_kind='artifact' AND e.artifact_id='hylla.work' AND e.branch='main'
           AND e.relation_kind='receipt_of'
         ORDER BY e.rowid,n.version_start",
    )?;
    let mut rows = stmt.query([])?;
    let mut held: Option<(i64, i64, Option<i64>)> = None;
    while let Some(row) = rows.next()? {
        let edge: i64 = row.get(0)?;
        if held.as_ref().is_none_or(|(id, _, _)| *id != edge) {
            if held.is_some_and(|(_, covered, end)| end.is_none_or(|end| covered < end)) {
                return Err(corrupt(
                    "legacy receipt source does not cover its edge window",
                ));
            }
            held = Some((edge, row.get(1)?, row.get(2)?));
        }
        let start: Option<i64> = row.get(3)?;
        let end: Option<i64> = row.get(4)?;
        let source = node_id(row.get(7)?)?;
        let invalid = |reason: &str| SqliteError::WorkNodeCorrupt {
            id: source.clone(),
            reason: reason.into(),
        };
        let kind: Option<String> = row.get(5)?;
        if kind.as_deref() != Some("work.receipt") {
            return Err(invalid(
                "legacy receipt edge has an absent or invalid source",
            ));
        }
        let content: Option<String> = row.get(6)?;
        let content = content.ok_or_else(|| invalid("legacy receipt source has no content"))?;
        let payload: serde_json::Value =
            serde_json::from_str(&content).map_err(|e| invalid(&e.to_string()))?;
        let record = payload
            .get("receipt")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| invalid("legacy receipt source has no record"))?;
        let recipient = record
            .get("to")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| invalid("legacy receipt source has no recipient"))?;
        if recipient.trim().is_empty()
            || payload.get("author").and_then(serde_json::Value::as_str) != Some(recipient)
            || !matches!(
                record.get("stage").and_then(serde_json::Value::as_str),
                Some("delivered" | "received" | "pushed")
            )
            || !record
                .get("at")
                .and_then(serde_json::Value::as_str)
                .is_some_and(hylla_model::is_rfc3339_timestamp)
        {
            return Err(invalid("legacy receipt source has an invalid record"));
        }
        let (_, covered, edge_end) = held.as_mut().expect("edge initialized");
        if start.is_none_or(|start| start > *covered) {
            return Err(corrupt("legacy receipt source has a window hole"));
        }
        *covered = (*covered).max(end.unwrap_or(i64::MAX));
        if edge_end.is_none() && end.is_none() {
            *edge_end = Some(i64::MAX);
        }
    }
    if held.is_some_and(|(_, covered, end)| end.is_none_or(|end| covered < end)) {
        return Err(corrupt(
            "legacy receipt source does not cover its edge window",
        ));
    }
    Ok(())
}

/// The format stamp and the copied state commit with graph cleanup. A second opener
/// rechecks the stamp after taking the write lock, so it cannot import late legacy writes.
pub(crate) fn ensure_schema_with_aliases(
    conn: &mut Connection,
    aliases: Option<&crate::board_header_settings::Aliases>,
) -> Result<(), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS work_current_metadata (
        uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
        scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
        format INTEGER NOT NULL, revision INTEGER NOT NULL DEFAULT 0,
        applied_aliases_digest TEXT NULL,
        PRIMARY KEY(scope_kind,artifact_id,branch));
        CREATE TABLE IF NOT EXISTS work_current_receipts (
        scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
        id TEXT NOT NULL, uuid TEXT NOT NULL, item TEXT NOT NULL, recipient TEXT NOT NULL,
        stage TEXT NOT NULL CHECK(stage IN ('delivered','received','pushed')),
        author_id TEXT, at TEXT NOT NULL,
        PRIMARY KEY(scope_kind,artifact_id,branch,item,recipient,stage),
        UNIQUE(scope_kind,artifact_id,branch,id));
        CREATE INDEX IF NOT EXISTS idx_work_current_receipts_recipient ON work_current_receipts(scope_kind,artifact_id,branch,recipient,stage,item);
        CREATE TABLE IF NOT EXISTS work_current_notices (
        scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
        id TEXT NOT NULL, uuid TEXT NOT NULL, key TEXT NOT NULL, record TEXT NOT NULL CHECK(json_valid(record)),
        PRIMARY KEY(scope_kind,artifact_id,branch,key));")?;
    let has_alias_stamp = {
        let mut columns = tx.prepare("PRAGMA table_info(work_current_metadata)")?;
        let names = columns
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        names.iter().any(|name| name == "applied_aliases_digest")
    };
    if !has_alias_stamp {
        tx.execute_batch(
            "ALTER TABLE work_current_metadata ADD COLUMN applied_aliases_digest TEXT NULL",
        )?;
    }
    let initialized: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM work_current_metadata WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main' AND format=1)", [], |row| row.get(0))?;
    if initialized {
        crate::work_board_header_graph::ensure_backfill(&tx, aliases)?;
        tx.commit()?;
        return Ok(());
    }
    let kind = "artifact";
    let artifact = "hylla.work";
    let branch = "main";
    let working: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND (version_start % 1000000 != 0 OR (version_end IS NOT NULL AND version_end % 1000000 != 0))) OR EXISTS(SELECT 1 FROM edges WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND (version_start % 1000000 != 0 OR (version_end IS NOT NULL AND version_end % 1000000 != 0)))", (kind,artifact,branch), |row| row.get(0))?;
    if working {
        return Err(corrupt(
            "current metadata migration refuses working graph windows",
        ));
    }
    validate_legacy_receipt_windows(&tx)?;
    // A routing edge cannot survive cutover without a receipt source.
    let malformed_route: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM edges e WHERE e.scope_kind=?1 AND e.artifact_id=?2 AND e.branch=?3 AND e.relation_kind='receipt_of' AND NOT EXISTS(SELECT 1 FROM nodes n WHERE n.scope_kind=e.scope_kind AND n.artifact_id=e.artifact_id AND n.branch=e.branch AND n.node_id=e.from_id AND n.kind='work.receipt' AND (n.version_end IS NULL OR n.version_end>e.version_start) AND (e.version_end IS NULL OR n.version_start<e.version_end)))", (kind,artifact,branch), |row| row.get(0))?;
    if malformed_route {
        return Err(corrupt("legacy receipt_of edge has no live receipt source"));
    }
    let floor = crate::reads::scope_high_water(&tx, kind, artifact, branch, None)?.value();
    let mut receipts = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT node_id,content FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND kind='work.receipt' AND version_end IS NULL ORDER BY version_start")?;
        let mut rows = stmt.query((kind, artifact, branch))?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let content: String = row.get(1)?;
            let payload: serde_json::Value = serde_json::from_str(&content)
                .map_err(|e| corrupt(format!("receipt {id}: {e}")))?;
            let text = |key: &str| {
                payload
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| corrupt(format!("receipt {id} missing {key}")))
            };
            let record = payload
                .get("receipt")
                .ok_or_else(|| corrupt(format!("receipt {id} missing record")))?;
            let rec_text = |key: &str| {
                record
                    .get(key)
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| corrupt(format!("receipt {id} missing {key}")))
            };
            let recipient = rec_text("to")?;
            if recipient != text("author")? {
                return Err(corrupt(format!(
                    "receipt {id} author differs from recipient"
                )));
            }
            let stage = match rec_text("stage")? {
                "delivered" => WorkReceiptStage::Delivered,
                "received" => WorkReceiptStage::Received,
                "pushed" => WorkReceiptStage::Pushed,
                _ => return Err(corrupt(format!("receipt {id} invalid stage"))),
            };
            let mut edge_stmt = tx.prepare("SELECT to_id FROM edges WHERE scope_kind=? AND artifact_id=? AND branch=? AND from_id=? AND relation_kind='receipt_of' AND version_end IS NULL")?;
            let targets = edge_stmt
                .query_map((kind, artifact, branch, &id), |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            if targets.len() != 1 {
                return Err(corrupt(format!("receipt {id} must name exactly one item")));
            }
            let valid: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_end IS NULL AND kind IN ('work.card','work.comment','work.question','work.answer'))", (kind,artifact,branch,&targets[0]), |r| r.get(0))?;
            if !valid {
                return Err(corrupt(format!(
                    "receipt {id} names an absent or invalid item"
                )));
            }
            receipts.push(WorkReceiptMetadata {
                id: node_id(id.clone())?,
                uuid: text("uuid")?.to_owned(),
                item: node_id(targets[0].clone())?,
                recipient: recipient.to_owned(),
                stage,
                author_id: match payload.get("author_id") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(serde_json::Value::String(id)) => Some(id.clone()),
                    _ => return Err(corrupt("invalid receipt author id")),
                },
                at: rec_text("at")?.to_owned(),
            });
        }
    }
    // Unexpected graph relationships must not disappear with metadata cleanup.
    let unexpected: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM edges e WHERE e.scope_kind=?1 AND e.artifact_id=?2 AND e.branch=?3 AND (EXISTS(SELECT 1 FROM nodes n WHERE n.scope_kind=e.scope_kind AND n.artifact_id=e.artifact_id AND n.branch=e.branch AND n.node_id=e.to_id AND n.kind IN ('work.receipt','work.notice')) OR EXISTS(SELECT 1 FROM nodes n WHERE n.scope_kind=e.scope_kind AND n.artifact_id=e.artifact_id AND n.branch=e.branch AND n.node_id=e.from_id AND n.kind IN ('work.receipt','work.notice') AND (n.kind='work.notice' OR e.relation_kind!='receipt_of'))))", (kind,artifact,branch), |r| r.get(0))?;
    if unexpected {
        return Err(corrupt("legacy metadata has unexpected graph edges"));
    }
    for receipt in &receipts {
        insert_receipt(&tx, kind, artifact, branch, receipt)?;
    }
    // Notices are current state too; an installation not cleaned in advance keeps its bell.
    {
        let mut stmt = tx.prepare("SELECT node_id,content FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND kind='work.notice' AND version_end IS NULL")?;
        let mut rows = stmt.query((kind, artifact, branch))?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let text: String = row.get(1)?;
            let payload: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
            let uuid = payload
                .get("uuid")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| corrupt("notice has no UUID"))?;
            hylla_storage::validate_work_embedding_uuid(uuid)
                .map_err(|e| corrupt(e.to_string()))?;
            let key = id
                .strip_prefix("hylla.work@main/notice/")
                .ok_or_else(|| corrupt("notice has invalid identity"))?;
            checked_notice(&WorkNoticeMetadata {
                id: node_id(id.clone())?,
                uuid: uuid.to_owned(),
                key: key.to_owned(),
                record: payload
                    .get("notice")
                    .cloned()
                    .ok_or_else(|| corrupt("notice has no record"))?,
            })?;
        }
    }
    tx.execute("INSERT INTO work_current_notices(scope_kind,artifact_id,branch,id,uuid,key,record) SELECT scope_kind,artifact_id,branch,node_id,json_extract(content,'$.uuid'),substr(node_id,instr(node_id,'/notice/')+8),json_extract(content,'$.notice') FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND kind='work.notice' AND version_end IS NULL", (kind,artifact,branch))?;
    tx.execute("INSERT INTO graph_high_water_floors(scope_kind,artifact_id,branch,floor) VALUES(?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET floor=MAX(floor,excluded.floor)", (kind,artifact,branch,floor))?;
    let doomed = "SELECT node_id FROM nodes WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND kind IN ('work.receipt','work.notice')";
    tx.execute(&format!("DELETE FROM edges WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND from_id IN ({doomed})"), (kind,artifact,branch))?;
    // Work stores need no vector table; corpus stores must retire their metadata vectors.
    let has_embeddings: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='node_embeddings')",
        [],
        |row| row.get(0),
    )?;
    if has_embeddings {
        tx.execute(&format!("DELETE FROM node_embeddings WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id IN ({doomed})"), (kind,artifact,branch))?;
    }
    for table in [
        "work_receipt_routes",
        "summary_replacements_due",
        "doi_nodes",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id IN ({doomed})"), (kind,artifact,branch))?;
    }
    tx.execute(&format!("DELETE FROM work_embedding_coverage WHERE artifact_id=?2 AND branch=?3 AND node_id IN ({doomed})"), (kind,artifact,branch))?;
    tx.execute(
        &format!("DELETE FROM activation WHERE node_id IN ({doomed})"),
        (kind, artifact, branch),
    )?;
    tx.execute("DELETE FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND kind IN ('work.receipt','work.notice')", (kind,artifact,branch))?;
    tx.execute("INSERT INTO artifact_mutation_epochs(artifact_id,branch,epoch) VALUES(?,?,1) ON CONFLICT(artifact_id,branch) DO UPDATE SET epoch=epoch+1", (artifact,branch))?;
    tx.execute("INSERT INTO work_current_metadata(scope_kind,artifact_id,branch,format,revision) VALUES(?,?,?,1,0)", (kind,artifact,branch))?;
    crate::work_board_header_graph::ensure_backfill(&tx, aliases)?;
    tx.commit()?;
    Ok(())
}

// The held identity drives every seek. Driving from cards would revisit their
// entire discussion on every unchanged poll.
const BOARD_RECEIPT_MEMBERS_SQL: &str = "
WITH cards AS MATERIALIZED (SELECT value AS id FROM json_each(?4)),
held AS MATERIALIZED (
    SELECT DISTINCT h.value AS id, n.kind FROM json_each(?5) h
    CROSS JOIN nodes n
    WHERE n.scope_kind=?1 AND n.artifact_id=?2 AND n.branch=?3
      AND n.node_id=h.value AND +n.version_start<=?6
      AND (n.version_end IS NULL OR n.version_end>?6)
)
SELECT id, id AS card FROM held
WHERE kind='work.card' AND id IN (SELECT id FROM cards)
UNION
SELECT h.id, e.to_id FROM held h CROSS JOIN edges e
WHERE h.kind IN ('work.comment','work.outcome','work.question')
  AND e.scope_kind=?1 AND e.artifact_id=?2 AND e.branch=?3
  AND e.from_id=h.id AND +e.relation_kind='on'
  AND +e.version_start<=?6 AND (e.version_end IS NULL OR e.version_end>?6)
  AND +e.to_id IN (SELECT id FROM cards)
UNION
SELECT h.id, e.to_id FROM held h CROSS JOIN edges a CROSS JOIN edges e
WHERE h.kind='work.answer'
  AND a.scope_kind=?1 AND a.artifact_id=?2 AND a.branch=?3
  AND a.from_id=h.id AND +a.relation_kind='answers'
  AND +a.version_start<=?6 AND (a.version_end IS NULL OR a.version_end>?6)
  AND EXISTS (
    SELECT 1 FROM nodes q
    WHERE q.scope_kind=?1 AND q.artifact_id=?2 AND q.branch=?3
      AND q.node_id=a.to_id AND q.kind='work.question'
      AND +q.version_start<=?6 AND (q.version_end IS NULL OR q.version_end>?6))
  AND e.scope_kind=?1 AND e.artifact_id=?2 AND e.branch=?3
  AND e.from_id=a.to_id AND +e.relation_kind='on'
  AND +e.version_start<=?6 AND (e.version_end IS NULL OR e.version_end>?6)
  AND +e.to_id IN (SELECT id FROM cards)
ORDER BY 1, 2";

impl SqliteStorage {
    pub async fn work_board_receipt_members_at(
        &self,
        scope: &Scope,
        cards: &[hylla_model::NodeId],
        held: &[hylla_model::NodeId],
        at: hylla_model::Snapshot,
    ) -> Result<Vec<(hylla_model::NodeId, hylla_model::NodeId)>, SqliteError> {
        let scope = scope.clone();
        let cards = serde_json::to_string(cards).map_err(|e| corrupt(e.to_string()))?;
        let held = serde_json::to_string(held).map_err(|e| corrupt(e.to_string()))?;
        let diagnostics = std::sync::Arc::clone(&self.read_diagnostics);
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                let bindings = (kind, artifact, branch, &cards, &held, at.value());
                if held != "[]" {
                    diagnostics.membership_plan(conn, BOARD_RECEIPT_MEMBERS_SQL, bindings);
                }
                let mut stmt = conn.prepare(BOARD_RECEIPT_MEMBERS_SQL)?;
                diagnostics.count(crate::read_diagnostics::ReadEvent::MetadataStatement);
                let mut rows = stmt.query(bindings)?;
                let mut members = Vec::new();
                while let Some(row) = rows.next()? {
                    members.push((node_id(row.get(0)?)?, node_id(row.get(1)?)?));
                }
                drop(rows);
                diagnostics.statement_steps(&stmt);
                Ok(members)
            })
            .await
    }

    pub async fn work_notices_metadata(
        &self,
        scope: &Scope,
    ) -> Result<Vec<WorkNoticeMetadata>, SqliteError> {
        let scope = scope.clone();
        self.conn.with_read(move |conn| {
            let (kind,artifact,branch) = scope_columns(&scope);
            let mut stmt = conn.prepare("SELECT json_object('id',id,'uuid',uuid,'key',key,'record',json(record)) FROM work_current_notices WHERE scope_kind=? AND artifact_id=? AND branch=?")?;
            let mut rows = stmt.query((kind,artifact,branch))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let text: String = row.get(0)?;
                out.push(serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?);
            }
            Ok(out)
        }).await
    }

    pub async fn work_metadata_revision(&self, scope: &Scope) -> Result<i64, SqliteError> {
        let scope = scope.clone();
        self.conn.with_read(move |conn| {
            let (kind,artifact,branch) = scope_columns(&scope);
            Ok(conn.query_row("SELECT revision FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1", (kind,artifact,branch), |r| r.get(0))?)
        }).await
    }

    pub async fn work_receipts_metadata(
        &self,
        scope: &Scope,
        items: &[hylla_model::NodeId],
        recipients: &[String],
    ) -> Result<Vec<WorkReceiptMetadata>, SqliteError> {
        let scope = scope.clone();
        let items = serde_json::to_string(items).map_err(|e| corrupt(e.to_string()))?;
        let recipients = serde_json::to_string(recipients).map_err(|e| corrupt(e.to_string()))?;
        self.conn.with_read(move |conn| {
            let (kind,artifact,branch) = scope_columns(&scope);
            let mut stmt = conn.prepare("SELECT json_object('id',id,'uuid',uuid,'item',item,'recipient',recipient,'stage',stage,'author_id',author_id,'at',at) FROM work_current_receipts WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND item IN (SELECT value FROM json_each(?4)) AND (json_array_length(?5)=0 OR recipient IN (SELECT value FROM json_each(?5))) ORDER BY at,id")?;
            let mut rows = stmt.query((kind,artifact,branch,&items,&recipients))?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let text: String = row.get(0)?;
                let receipt: WorkReceiptMetadata = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
                checked_receipt(&receipt)?;
                out.push(receipt);
            }
            Ok(out)
        }).await
    }

    pub async fn work_receipts_metadata_at_current_pin(
        &self,
        scope: &Scope,
        at: Option<hylla_model::Snapshot>,
        items: Option<&[hylla_model::NodeId]>,
        recipients: &[String],
    ) -> Result<(hylla_model::Snapshot, Option<WorkCurrentMetadata>), SqliteError> {
        let scope = scope.clone();
        let items = items
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| corrupt(e.to_string()))?;
        let recipients = serde_json::to_string(recipients).map_err(|e| corrupt(e.to_string()))?;
        let counter = std::sync::Arc::clone(&self.reader_high_water_queries);
        let diagnostics = std::sync::Arc::clone(&self.read_diagnostics);
        let _phase = diagnostics.phase("receipt_metadata_capture_including_pin");
        self.conn.with_read(move |conn| {
            let (kind, artifact, branch) = scope_columns(&scope);
            let current = crate::reads::scope_high_water(conn, kind, artifact, branch, Some(&counter))?;
            if at.is_some_and(|at| current != at) {
                return Ok((current, None));
            }
            diagnostics.count(crate::read_diagnostics::ReadEvent::MetadataStatement);
            let revision = conn.query_row("SELECT revision FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1", (kind, artifact, branch), |row| row.get(0))?;
            // Keep the selected-item predicate indexable; a nullable OR would
            // walk every receipt in the scope even for an empty selection.
            let selection = if items.is_some() {
                "item IN (SELECT value FROM json_each(?4))"
            } else {
                "?4 IS NULL"
            };
            let sql = format!("SELECT json_object('id',id,'uuid',uuid,'item',item,'recipient',recipient,'stage',stage,'author_id',author_id,'at',at) FROM work_current_receipts WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND {selection} AND (json_array_length(?5)=0 OR recipient IN (SELECT value FROM json_each(?5))) ORDER BY at,id");
            let mut stmt = conn.prepare(&sql)?;
            diagnostics.count(crate::read_diagnostics::ReadEvent::MetadataStatement);
            let mut rows = stmt.query((kind, artifact, branch, &items, &recipients))?;
            let mut receipts = Vec::new();
            while let Some(row) = rows.next()? {
                diagnostics.count(crate::read_diagnostics::ReadEvent::MetadataReceipt);
                let text: String = row.get(0)?;
                let receipt: WorkReceiptMetadata = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
                checked_receipt(&receipt)?;
                receipts.push(receipt);
            }
            drop(rows);
            diagnostics.statement_steps(&stmt);
            Ok((current, Some(WorkCurrentMetadata { revision, receipts, notices: Vec::new() })))
        }).await
    }

    pub async fn work_current_metadata(
        &self,
        scope: &Scope,
    ) -> Result<WorkCurrentMetadata, SqliteError> {
        let scope = scope.clone();
        self.conn.with_read(move |conn| {
            let (kind,artifact,branch) = scope_columns(&scope);
            let revision = conn.query_row("SELECT revision FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1", (kind,artifact,branch), |r| r.get(0))?;
            let receipts = receipt_rows(conn, kind,artifact,branch)?;
            let mut stmt = conn.prepare("SELECT id,uuid,key,record FROM work_current_notices WHERE scope_kind=? AND artifact_id=? AND branch=?")?;
            let mut rows = stmt.query((kind,artifact,branch))?;
            let mut notices = Vec::new();
            while let Some(row) = rows.next()? {
                let uuid: String = row.get(1)?;
                let key: String = row.get(2)?;
                let record: String = row.get(3)?;
                notices.push(WorkNoticeMetadata {
                    id: node_id(row.get::<_, String>(0)?)?,
                    uuid,
                    key,
                    record: serde_json::from_str(&record).map_err(|e| corrupt(e.to_string()))?,
                });
            }
            Ok(WorkCurrentMetadata { revision, receipts, notices })
        }).await
    }

    pub async fn write_work_receipt_metadata(
        &self,
        scope: &Scope,
        rows: &[WorkReceiptMetadata],
    ) -> Result<Vec<WorkReceiptMetadataWrite>, SqliteError> {
        self.write_receipts(scope, rows, None, &[]).await
    }

    pub async fn write_work_viewed_receipts(
        &self,
        scope: &Scope,
        card: &hylla_model::NodeId,
        rows: &[WorkReceiptMetadata],
        accepted: &[String],
    ) -> Result<Vec<WorkReceiptMetadataWrite>, SqliteError> {
        self.write_receipts(scope, rows, Some(card.clone()), accepted)
            .await
    }

    async fn write_receipts(
        &self,
        scope: &Scope,
        rows: &[WorkReceiptMetadata],
        card: Option<hylla_model::NodeId>,
        accepted: &[String],
    ) -> Result<Vec<WorkReceiptMetadataWrite>, SqliteError> {
        let scope = scope.clone();
        let rows = rows.to_vec();
        let accepted = serde_json::to_string(accepted).map_err(|e| corrupt(e.to_string()))?;
        self.with_header_settings(move |conn, aliases| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let publication = crate::work_board_header_graph::begin_publication(&tx, &scope, aliases.as_ref())?;
            let (kind,artifact,branch) = scope_columns(&scope);
            let seeds = rows.iter().map(|row| row.item.clone()).collect();
            let headers = crate::work_board_header_graph::installed(&tx, &scope)?;
            let roots = if headers { crate::work_board_header_graph::roots(&tx, &scope, &seeds)? } else { Default::default() };
            if let Some(card) = &card {
                // This route belongs only to the trusted person, who may read private columns.
                // Return one sealed refusal for absent, foreign and unaddressed targets.
                let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_end IS NULL AND kind='work.card')", (kind,artifact,branch,card.as_str()), |r| r.get(0))?;
                if !exists { return Err(corrupt("Those items cannot be marked received.")); }
                for row in &rows {
                    if row.stage != WorkReceiptStage::Received { return Err(corrupt("Those items cannot be marked received.")); }
                    let allowed: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM nodes n WHERE n.scope_kind=?1 AND n.artifact_id=?2 AND n.branch=?3 AND n.node_id=?4 AND n.version_end IS NULL AND n.kind IN ('work.card','work.comment','work.question','work.answer') AND EXISTS(SELECT 1 FROM json_each(n.content,'$.to') addressed JOIN json_each(?5) accepted ON addressed.value=accepted.value) AND (n.node_id=?6 OR EXISTS(SELECT 1 FROM edges e WHERE e.scope_kind=n.scope_kind AND e.artifact_id=n.artifact_id AND e.branch=n.branch AND e.from_id=n.node_id AND e.to_id=?6 AND e.relation_kind='on' AND e.version_end IS NULL) OR EXISTS(SELECT 1 FROM edges a JOIN nodes q ON q.scope_kind=a.scope_kind AND q.artifact_id=a.artifact_id AND q.branch=a.branch AND q.node_id=a.to_id AND q.kind='work.question' AND q.version_end IS NULL JOIN edges e ON e.scope_kind=q.scope_kind AND e.artifact_id=q.artifact_id AND e.branch=q.branch AND e.from_id=q.node_id AND e.to_id=?6 AND e.relation_kind='on' AND e.version_end IS NULL WHERE a.scope_kind=n.scope_kind AND a.artifact_id=n.artifact_id AND a.branch=n.branch AND a.from_id=n.node_id AND a.relation_kind='answers' AND a.version_end IS NULL)))",
                        (kind,artifact,branch,row.item.as_str(),&accepted,card.as_str()), |r| r.get(0))?;
                    if !allowed { return Err(corrupt("Those items cannot be marked received.")); }
                }
            }
            for row in &rows {
                checked_receipt(row)?;
                let valid: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_end IS NULL AND kind IN ('work.card','work.comment','work.question','work.answer'))", (kind,artifact,branch,row.item.as_str()), |r| r.get(0))?;
                if !valid { return Err(corrupt(format!("receipt target {} is absent or invalid", row.item))); }
            }
            let mut out = Vec::new();
            let mut changed = false;
            for row in &rows {
                let written = insert_receipt(&tx,kind,artifact,branch,row)?;
                changed |= written;
                let stored = if written { row.clone() } else {
                    let text: String = tx.query_row("SELECT json_object('id',id,'uuid',uuid,'item',item,'recipient',recipient,'stage',stage,'author_id',author_id,'at',at) FROM work_current_receipts WHERE scope_kind=? AND artifact_id=? AND branch=? AND item=? AND recipient=? AND stage=?", (kind,artifact,branch,row.item.as_str(),&row.recipient,row.stage.as_str()), |r| r.get(0))?;
                    serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?
                };
                out.push(WorkReceiptMetadataWrite { receipt: stored, written });
            }
            if headers {
                crate::work_board_header_graph::finish(&tx, &scope, roots, &seeds, changed, aliases.as_ref(), publication)?;
            } else if changed {
                bump(&tx,kind,artifact,branch)?;
            }
            tx.commit()?;
            Ok(out)
        }).await
    }

    pub async fn mutate_work_notice_metadata(
        &self,
        scope: &Scope,
        mutation: WorkNoticeMutation,
    ) -> Result<usize, SqliteError> {
        let scope = scope.clone();
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (kind,artifact,branch) = scope_columns(&scope);
            let mut changed = 0;
            match &mutation {
                WorkNoticeMutation::Add(row) => {
                    checked_notice(row)?;
                    changed = tx.execute("INSERT INTO work_current_notices(scope_kind,artifact_id,branch,id,uuid,key,record) VALUES(?,?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,key) DO NOTHING", (kind,artifact,branch,row.id.as_str(),row.uuid.to_string(),row.key.to_string(),row.record.to_string()))?;
                }
                WorkNoticeMutation::Read(keys) => for key in keys {
                    changed += tx.execute("UPDATE work_current_notices SET record=json_set(record,'$.read',json('true')),uuid=(lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || substr(lower(hex(randomblob(2))),2) || '-' || substr('89ab',1+(random() & 3),1) || substr(lower(hex(randomblob(2))),2) || '-' || lower(hex(randomblob(6)))) WHERE scope_kind=? AND artifact_id=? AND branch=? AND key=? AND json_extract(record,'$.read')=0", (kind,artifact,branch,key.to_string()))?;
                },
                WorkNoticeMutation::Clear(keys) => for key in keys {
                    changed += tx.execute("DELETE FROM work_current_notices WHERE scope_kind=? AND artifact_id=? AND branch=? AND key=?", (kind,artifact,branch,key.to_string()))?;
                },
            }
            if changed != 0 { bump(&tx,kind,artifact,branch)?; }
            tx.commit()?;
            Ok(changed)
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn board_receipt_membership_matches_independent_expected_sets_at_scope_and_pin() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.conn.with_conn(|conn| {
            for (artifact, branch, key, kind) in [
                ("hylla.work", "main", "card/c", "work.card"),
                ("hylla.work", "main", "comment/c", "work.comment"),
                ("hylla.work", "main", "outcome/o", "work.outcome"),
                ("hylla.work", "main", "question/q", "work.question"),
                ("hylla.work", "main", "answer/a", "work.answer"),
                ("hylla.work", "main", "comment/closed", "work.comment"),
                ("hylla.work", "main", "comment/new", "work.comment"),
                ("hylla.work", "main", "answer/closed", "work.answer"),
                ("hylla.work", "main", "comment/cross-scope-edge", "work.comment"),
                ("other", "main", "comment/foreign", "work.comment"),
                ("hylla.work", "other", "comment/branch", "work.comment"),
            ] {
                conn.execute("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start) VALUES('artifact',?,?,?,?,?,1)",
                    (artifact, branch, format!("hylla.work@main/{key}"), kind, key))?;
            }
            for (artifact, branch, from, to, relation, start, end) in [
                ("hylla.work", "main", "comment/c", "card/c", "on", 1, None),
                ("hylla.work", "main", "outcome/o", "card/c", "on", 1, None),
                ("hylla.work", "main", "question/q", "card/c", "on", 1, None),
                ("hylla.work", "main", "answer/a", "question/q", "answers", 1, None),
                ("hylla.work", "main", "comment/closed", "card/c", "on", 1, Some(5)),
                ("hylla.work", "main", "comment/new", "card/c", "on", 6, None),
                ("hylla.work", "main", "answer/closed", "question/q", "answers", 1, Some(5)),
                ("other", "main", "comment/foreign", "card/c", "on", 1, None),
                ("other", "main", "comment/cross-scope-edge", "card/c", "on", 1, None),
                ("hylla.work", "other", "comment/branch", "card/c", "on", 1, None),
            ] {
                conn.execute("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end) VALUES('artifact',?,?,?,?,'dependency',?,'test',1,'extracted',?,?)",
                    (artifact, branch, format!("hylla.work@main/{from}"), format!("hylla.work@main/{to}"), relation, start, end))?;
            }
            Ok(())
        }).await.unwrap();
        let id = |key: &str| node_id(format!("hylla.work@main/{key}")).unwrap();
        let scope = Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap());
        let held: Vec<_> = [
            "card/c",
            "comment/c",
            "outcome/o",
            "question/q",
            "answer/a",
            "comment/closed",
            "comment/new",
            "answer/closed",
            "comment/foreign",
            "comment/branch",
            "comment/cross-scope-edge",
            "card/forged",
        ]
        .into_iter()
        .map(id)
        .collect();
        for (pin, keys) in [
            (
                4,
                vec![
                    "card/c",
                    "comment/c",
                    "outcome/o",
                    "question/q",
                    "answer/a",
                    "comment/closed",
                    "answer/closed",
                ],
            ),
            (
                5,
                vec!["card/c", "comment/c", "outcome/o", "question/q", "answer/a"],
            ),
            (
                6,
                vec![
                    "card/c",
                    "comment/c",
                    "outcome/o",
                    "question/q",
                    "answer/a",
                    "comment/new",
                ],
            ),
        ] {
            let mut expected: Vec<_> = keys
                .into_iter()
                .map(|key| (id(key), id("card/c")))
                .collect();
            expected.sort();
            assert_eq!(
                storage
                    .work_board_receipt_members_at(
                        &scope,
                        &[id("card/c")],
                        &held,
                        hylla_model::Snapshot::new(pin)
                    )
                    .await
                    .unwrap(),
                expected
            );
        }
        assert!(
            storage
                .work_board_receipt_members_at(&scope, &[], &held, hylla_model::Snapshot::new(6))
                .await
                .unwrap()
                .is_empty(),
            "archived cards removed by the server selection prune their entire thread"
        );
    }

    #[tokio::test]
    async fn board_receipt_membership_vm_work_does_not_walk_unheld_discussion() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.conn.with_conn(|conn| {
            conn.execute_batch("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start) VALUES('artifact','hylla.work','main','hylla.work@main/comment/held','work.comment','held',1);
                INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start) VALUES('artifact','hylla.work','main','hylla.work@main/comment/held','hylla.work@main/card/c','dependency','on','test',1,'extracted',1);")?;
            let mut costs = Vec::new();
            for count in [16, 4096] {
                conn.execute_batch(&format!("WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<{count}) INSERT OR IGNORE INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start) SELECT 'artifact','hylla.work','main','unheld-'||n,'hylla.work@main/card/c','dependency','on','test',1,'extracted',1 FROM seq;"))?;
                let mut stmt = conn.prepare(BOARD_RECEIPT_MEMBERS_SQL)?;
                let members = stmt.query_map(("artifact", "hylla.work", "main", "[\"hylla.work@main/card/c\"]", "[\"hylla.work@main/comment/held\"]", 2), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
                assert_eq!(members, vec![("hylla.work@main/comment/held".to_owned(), "hylla.work@main/card/c".to_owned())]);
                costs.push((stmt.get_status(rusqlite::StatementStatus::VmStep), stmt.get_status(rusqlite::StatementStatus::FullscanStep)));
            }
            assert_eq!(costs[0], costs[1], "unchanged membership must not walk the card's growing discussion: {costs:?}");
            eprintln!("receipt membership (VM, fullscan)={costs:?}");
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn board_receipt_membership_relation_disqualification_plan_and_vm_diagnostic() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.conn.with_conn(|conn| {
            let mut held = Vec::new();
            let mut owners = Vec::new();
            let cards: Vec<_> = (0..256)
                .map(|card| format!("hylla.work@main/card/diagnostic-{card:03}"))
                .collect();
            {
                let tx = conn.transaction()?;
                let mut node = tx.prepare("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end) VALUES('artifact','hylla.work','main',?1,?2,?1,1,?3)")?;
                let mut edge = tx.prepare("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end) VALUES('artifact','hylla.work','main',?1,?2,'dependency',?3,'test',1,'extracted',1,?4)")?;
                for card in &cards {
                    node.execute((card, "work.card", None::<i64>))?;
                    held.push(card.clone());
                    owners.push(card.clone());
                    for thread in 0..5 {
                        let comment = format!("{card}-comment-{thread}");
                        let question = format!("{card}-question-{thread}");
                        let answer = format!("{card}-answer-{thread}");
                        for (id, kind) in [
                            (&comment, "work.comment"),
                            (&question, "work.question"),
                            (&answer, "work.answer"),
                        ] {
                            node.execute((id, kind, None::<i64>))?;
                            held.push(id.clone());
                            owners.push(card.clone());
                        }
                        edge.execute((&comment, card, "on", None::<i64>))?;
                        edge.execute((&question, card, "on", None::<i64>))?;
                        edge.execute((&answer, &question, "answers", None::<i64>))?;
                    }
                }
                // Unheld open and closed threads keep the index population fixed
                // while the bound selections change. Closed rows end at the pin.
                for (card_index, card) in cards.iter().enumerate() {
                    for (state, end) in [("open", None), ("closed", Some(2_i64))] {
                        let comment = format!("hylla.work@main/comment/unheld-{state}-{card_index:03}");
                        let question = format!("hylla.work@main/question/unheld-{state}-{card_index:03}");
                        let answer = format!("hylla.work@main/answer/unheld-{state}-{card_index:03}");
                        for (id, kind) in [
                            (&comment, "work.comment"),
                            (&question, "work.question"),
                            (&answer, "work.answer"),
                        ] {
                            node.execute((id, kind, end))?;
                        }
                        edge.execute((&comment, card, "on", end))?;
                        edge.execute((&question, card, "on", end))?;
                        edge.execute((&answer, &question, "answers", end))?;
                    }
                }
                drop(edge);
                drop(node);
                tx.commit()?;
            }
            assert_eq!(held.len(), 4096);
            assert_eq!(BOARD_RECEIPT_MEMBERS_SQL.matches("e.relation_kind='on'").count(), 2);
            assert_eq!(BOARD_RECEIPT_MEMBERS_SQL.matches("a.relation_kind='answers'").count(), 1);
            let candidate = BOARD_RECEIPT_MEMBERS_SQL
                .replace("+e.relation_kind='on'", "e.relation_kind='on'")
                .replace("+a.relation_kind='answers'", "a.relation_kind='answers'");
            // A crossed-axis sweep avoids paying for the largest held set three
            // times. Both alternatives always drain the same finite graph.
            let shapes = [(1, 256), (16, 256), (256, 256), (4096, 256), (256, 1), (256, 16)];
            eprintln!("receipt relation diagnostic: nodes=5632 edges=5376; held=4096 (256 cards, 1280 each comments/questions/answers); unheld=1536 (768 open, 768 closed); pin=2; shapes={shapes:?}; no performance threshold");
            for (held_count, card_count) in shapes {
                let cards_json = serde_json::to_string(&cards[..card_count]).unwrap();
                let held_json = serde_json::to_string(&held[..held_count]).unwrap();
                let mut expected: Vec<_> = held[..held_count].iter()
                    .zip(&owners[..held_count])
                    .filter(|(_, card)| cards[..card_count].contains(card))
                    .map(|(item, card)| (item.clone(), card.clone()))
                    .collect();
                expected.sort();
                let mut alternatives = Vec::new();
                for (label, sql) in [("current-unary-plus", BOARD_RECEIPT_MEMBERS_SQL), ("alternative-without-relation-plus", candidate.as_str())] {
                    let bindings = ("artifact", "hylla.work", "main", &cards_json, &held_json, 2_i64);
                    let mut explain = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let plan = explain.query_map(bindings, |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, i64>(2)?, row.get::<_, String>(3)?))
                    })?.collect::<Result<Vec<_>, _>>()?;
                    eprintln!("receipt relation {label}: held={held_count} cards={card_count} bound EXPLAIN QUERY PLAN={plan:#?}");
                    let mut stmt = conn.prepare(sql)?;
                    let members = stmt.query_map(bindings, |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?.collect::<Result<Vec<_>, _>>()?;
                    let vm = stmt.get_status(rusqlite::StatementStatus::VmStep);
                    let fullscan = stmt.get_status(rusqlite::StatementStatus::FullscanStep);
                    eprintln!("receipt relation {label}: held={held_count} cards={card_count} rows={} VmStep={vm} FullscanStep={fullscan}", members.len());
                    assert_eq!(members, expected, "{label}: held={held_count} cards={card_count}");
                    alternatives.push(members);
                }
                assert_eq!(alternatives[0], alternatives[1], "exact (item, card) equality: held={held_count} cards={card_count}");
            }
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn board_receipt_membership_large_unanalyzed_board_seeks_each_held_source() {
        let dir = tempfile::tempdir().expect("owned board fixture");
        let storage = SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .expect("file adapter");
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        storage.conn.with_conn(|conn| {
            // Match settled_board's graph population and skew. Its fresh store has
            // no ANALYZE statistics; adding them would hide the partial-covering-index trap.
            let cards: Vec<_> = (0..1500)
                .map(|i| format!("hylla.work@main/card/{i:036}"))
                .collect();
            let mut held = cards.clone();
            let mut expected: Vec<_> = cards.iter().map(|id| (id.clone(), id.clone())).collect();
            {
                let tx = conn.transaction()?;
                let mut node = tx.prepare("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start) VALUES('artifact','hylla.work','main',?1,?2,?1,1)")?;
                let mut edge = tx.prepare("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start) VALUES('artifact','hylla.work','main',?1,?2,'dependency',?3,'test',1,'extracted',1)")?;
                for card in &cards {
                    node.execute((card, "work.card"))?;
                }
                for i in 0..26563 {
                    let comment = format!("hylla.work@main/comment/{i:049}");
                    let card = &cards[if i % 2 == 0 { 0 } else { (i / 2) % cards.len() }];
                    node.execute((&comment, "work.comment"))?;
                    edge.execute((&comment, card, "on"))?;
                    held.push(comment.clone());
                    expected.push((comment, card.clone()));
                }
                for i in 0..201 {
                    let question = format!("hylla.work@main/question/{i:036}");
                    let answer = format!("hylla.work@main/answer/{i:036}");
                    let card = &cards[i % cards.len()];
                    node.execute((&question, "work.question"))?;
                    node.execute((&answer, "work.answer"))?;
                    edge.execute((&question, card, "on"))?;
                    edge.execute((&answer, &question, "answers"))?;
                    held.extend([question.clone(), answer.clone()]);
                    expected.extend([(question, card.clone()), (answer, card.clone())]);
                }
                drop(edge);
                drop(node);
                tx.commit()?;
            }
            assert_eq!(held.len(), 28465);
            let has_stats: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='sqlite_stat1')",
                [], |row| row.get(0),
            )?;
            assert!(!has_stats, "fresh settled-board planner state must stay unanalyzed");
            let cards_json = serde_json::to_string(&cards).unwrap();
            let held_json = serde_json::to_string(&held).unwrap();
            let bindings = ("artifact", "hylla.work", "main", &cards_json, &held_json, 2_i64);
            let alternative = BOARD_RECEIPT_MEMBERS_SQL
                .replace("+e.relation_kind='on'", "e.relation_kind='on'")
                .replace("+a.relation_kind='answers'", "a.relation_kind='answers'");
            let explain = |sql: &str| -> Result<Vec<String>, rusqlite::Error> {
                conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                    .query_map(bindings, |row| row.get(3))?
                    .collect()
            };
            let old_plan = explain(&alternative)?;
            for index in ["idx_work_on_into", "idx_work_answers_into"] {
                assert!(old_plan.iter().any(|step| step.contains(index)
                    && !step.contains("from_id=?")),
                    "negative control must expose a scope-only reverse-index seek on {index}: {old_plan:#?}");
            }
            // EXPLAIN is enough for the slow control. Draining it would turn a
            // planner regression guard into a board-wide repeated scan itself.
            let current_plan = explain(BOARD_RECEIPT_MEMBERS_SQL)?;
            let source_seeks: Vec<_> = current_plan.iter()
                .filter(|step| step.starts_with("SEARCH e ") || step.starts_with("SEARCH a "))
                .collect();
            assert_eq!(source_seeks.len(), 3, "all three membership edge legs: {current_plan:#?}");
            assert!(source_seeks.iter().all(|step| step.contains("sqlite_autoindex_edges_")
                && step.contains("scope_kind=? AND artifact_id=? AND branch=? AND from_id=?")),
                "each held source must drive a primary-key seek: {current_plan:#?}");
            let mut stmt = conn.prepare(BOARD_RECEIPT_MEMBERS_SQL)?;
            let actual = stmt.query_map(bindings, |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?.collect::<Result<Vec<_>, _>>()?;
            expected.sort();
            assert_eq!(actual, expected, "fixture ownership, independent of either SQL alternative");
            let vm = stmt.get_status(rusqlite::StatementStatus::VmStep);
            assert!(vm > 0 && vm < 4_000_000,
                "28,465 held items must stay source-bounded, not scan each reverse index: VmStep={vm}");
            eprintln!("large receipt membership: held={} VmStep={vm} current={current_plan:#?} alternative={old_plan:#?}", held.len());
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn board_mark_empty_selection_captures_pin_and_revision_without_receipts() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        storage.ensure_work_receipt_schema().await.unwrap();
        let scope = Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").unwrap());
        let pin = storage.high_water(&scope).await.unwrap();
        let revision = storage.work_metadata_revision(&scope).await.unwrap();
        let (captured, metadata) = storage
            .work_receipts_metadata_at_current_pin(&scope, None, Some(&[]), &[])
            .await
            .unwrap();
        let metadata = metadata.expect("mark metadata is required");
        assert_eq!(captured, pin);
        assert_eq!(metadata.revision, revision);
        assert!(metadata.receipts.is_empty() && metadata.notices.is_empty());
    }

    async fn legacy_store(vectors: bool) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        if vectors {
            storage
                .configure_embedding_dim(std::num::NonZeroU32::new(2).expect("width"))
                .expect("vector declaration");
        }
        storage.ensure_schema().await.expect("base schema");
        storage.conn.execute_batch(
            "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
             VALUES('artifact','hylla.work','main','hylla.work@main/notice/closed','work.notice','closed',9000000,10000000,'{}');",
        ).await.expect("closed legacy metadata");
        storage
    }

    async fn scalar(storage: &SqliteStorage, sql: &'static str) -> i64 {
        storage
            .conn
            .with_read(move |conn| Ok(conn.query_row(sql, [], |row| row.get(0))?))
            .await
            .expect("scalar")
    }

    async fn migration_preserves_optional_vectors(vectors: bool) {
        let storage = legacy_store(vectors).await;
        if vectors {
            storage.conn.execute_batch(
                "INSERT INTO node_embeddings(scope_kind,artifact_id,branch,node_id,facet,embedding,version_start,version_end)
                 VALUES('artifact','hylla.work','main','hylla.work@main/notice/closed','content',zeroblob(8),9000000,10000000),
                       ('artifact','other','main','hylla.work@main/notice/closed','content',zeroblob(8),9000000,NULL);",
            ).await.expect("legacy and unrelated vectors");
        }
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("metadata migration");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("idempotent migration");
        assert_eq!(
            scalar(
                &storage,
                "SELECT count(node_id) FROM nodes WHERE artifact_id='hylla.work'"
            )
            .await,
            0
        );
        assert_eq!(scalar(&storage, "SELECT floor FROM graph_high_water_floors WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'").await, 10000000);
        assert_eq!(scalar(&storage, "SELECT format FROM work_current_metadata WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'").await, 1);
        assert_eq!(scalar(&storage, "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='node_embeddings')").await, i64::from(vectors));
        if vectors {
            assert_eq!(
                scalar(
                    &storage,
                    "SELECT count(node_id) FROM node_embeddings WHERE artifact_id='hylla.work'"
                )
                .await,
                0
            );
            assert_eq!(
                scalar(
                    &storage,
                    "SELECT count(node_id) FROM node_embeddings WHERE artifact_id='other'"
                )
                .await,
                1
            );
        }
    }

    #[tokio::test]
    async fn metadata_migration_without_vectors_keeps_the_table_absent_and_the_clock_floor() {
        migration_preserves_optional_vectors(false).await;
    }

    #[tokio::test]
    async fn metadata_migration_with_vectors_removes_only_legacy_metadata_vectors() {
        migration_preserves_optional_vectors(true).await;
    }

    async fn source_window_case(
        windows: &[(i64, Option<i64>)],
        edges: &[(i64, Option<i64>)],
        accepted: bool,
    ) {
        let storage = legacy_store(false).await;
        let windows = windows.to_vec();
        let edges = edges.to_vec();
        let expected_nodes = windows.len() as i64 + 2;
        let expected_edges = edges.len() as i64;
        storage.conn.with_conn(move |conn| {
            conn.execute_batch(
                "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                 VALUES('artifact','hylla.work','main','hylla.work@main/card/target','work.card','target',0,'{\"uuid\":\"00000000-0000-4000-8000-000000000002\",\"author\":\"builder\",\"body\":\"target\",\"title\":\"target\",\"column\":\"Running\"}');",
            )?;
            for &(start, end) in &windows {
                conn.execute(
                    "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                     VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','work.receipt','history',?,?,?)",
                    rusqlite::params![start * 1_000_000, end.map(|end| end * 1_000_000),
                        r#"{"uuid":"00000000-0000-4000-8000-000000000001","author":"reader","receipt":{"to":"reader","stage":"received","at":"2026-11-05T00:00:00Z"}}"#],
                )?;
            }
            for &(start, end) in &edges {
                conn.execute(
                    "INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end)
                     VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','hylla.work@main/card/target','dependency','receipt_of','fixture',1.0,'deterministic',?,?)",
                    rusqlite::params![start * 1_000_000, end.map(|end| end * 1_000_000)],
                )?;
            }
            Ok::<(), SqliteError>(())
        }).await.expect("premigration source windows");
        for attempt in 0..2 {
            let result = storage.ensure_work_receipt_schema().await;
            assert_eq!(
                result.is_ok(),
                accepted,
                "migration attempt {attempt}: {result:?}"
            );
            if !accepted {
                assert_eq!(
                    scalar(
                        &storage,
                        "SELECT count(node_id) FROM nodes WHERE artifact_id='hylla.work'"
                    )
                    .await,
                    expected_nodes
                );
                assert_eq!(
                    scalar(
                        &storage,
                        "SELECT count(from_id) FROM edges WHERE artifact_id='hylla.work'"
                    )
                    .await,
                    expected_edges
                );
                assert_eq!(scalar(&storage, "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_current_metadata')").await, 0);
            } else {
                assert_eq!(
                    scalar(
                        &storage,
                        "SELECT count(node_id) FROM nodes WHERE artifact_id='hylla.work'"
                    )
                    .await,
                    1
                );
                assert_eq!(
                    scalar(
                        &storage,
                        "SELECT count(from_id) FROM edges WHERE artifact_id='hylla.work'"
                    )
                    .await,
                    0
                );
            }
        }
    }

    #[tokio::test]
    async fn legacy_source_coverage_matches_open_adjacent_and_missing_windows() {
        for (windows, edges, accepted) in [
            (vec![], vec![(1, None)], false),
            (vec![(1, Some(3)), (5, None)], vec![(1, None)], false),
            (vec![(3, None)], vec![(1, Some(5))], false),
            (vec![(1, Some(3))], vec![(1, Some(5))], false),
            (vec![(1, Some(3)), (3, None)], vec![(1, None)], true),
            (vec![(1, Some(5))], vec![(1, Some(5))], true),
            (vec![(0, Some(7))], vec![(2, Some(5))], true),
            (
                vec![(1, Some(3)), (5, None)],
                vec![(1, Some(3)), (5, None)],
                true,
            ),
        ] {
            source_window_case(&windows, &edges, accepted).await;
        }
    }

    async fn measured_receipt_query(
        storage: &SqliteStorage,
        scope: &Scope,
        items: Option<&[hylla_model::NodeId]>,
    ) -> (Vec<WorkReceiptMetadata>, u64) {
        use crate::read_diagnostics::ReadEvent;

        let diagnostics = storage.read_diagnostics();
        let before = diagnostics.total(ReadEvent::MetadataReceiptVmStep);
        let (_, metadata) = storage
            .work_receipts_metadata_at_current_pin(scope, None, items, &[])
            .await
            .expect("real pinned metadata query");
        let steps = diagnostics.total(ReadEvent::MetadataReceiptVmStep) - before;
        assert!(steps > 0, "the observer must see SQLite execution");
        (metadata.expect("current metadata").receipts, steps)
    }

    #[tokio::test]
    async fn selected_receipt_query_vm_work_does_not_grow_with_unrelated_history() {
        let dir = tempfile::tempdir().expect("owned SQLite fixture");
        let storage = SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .expect("file adapter");
        storage.ensure_schema().await.expect("graph schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("metadata schema");
        let artifact = hylla_model::ArtifactRef::new("hylla.work", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let receipt = |key: &str| {
            let item = hylla_model::NodeIdBuilder::new(&artifact)
                .segment("card")
                .segment(key)
                .build();
            let escaped = item
                .as_str()
                .replace('%', "%25")
                .replace('/', "%2F")
                .replace('.', "%2E");
            WorkReceiptMetadata {
                id: node_id(format!("hylla.work@main/receipt/{escaped}.reader.received")).unwrap(),
                uuid: "00000000-0000-4000-8000-000000000001".into(),
                item,
                recipient: "reader".into(),
                stage: WorkReceiptStage::Received,
                author_id: None,
                at: "2026-11-05T00:00:00Z".into(),
            }
        };
        let selected = receipt("selected");
        let initial = selected.clone();
        storage
            .conn
            .with_conn(move |conn| {
                insert_receipt(conn, "artifact", "hylla.work", "main", &initial)?;
                Ok::<(), SqliteError>(())
            })
            .await
            .expect("selected receipt");
        storage.read_diagnostics().enable(true);
        let selection = std::slice::from_ref(&selected.item);
        let (small, selected_steps) =
            measured_receipt_query(&storage, &scope, Some(selection)).await;
        assert_eq!(small, vec![selected.clone()]);
        let (empty, empty_steps) = measured_receipt_query(&storage, &scope, Some(&[])).await;
        assert!(empty.is_empty());

        let history: Vec<_> = (0..512)
            .map(|i| receipt(&format!("unrelated-{i}")))
            .collect();
        storage
            .conn
            .with_conn(move |conn| {
                let tx = conn.transaction()?;
                for row in &history {
                    insert_receipt(&tx, "artifact", "hylla.work", "main", row)?;
                }
                tx.commit()?;
                Ok::<(), SqliteError>(())
            })
            .await
            .expect("unrelated receipt history");
        let (large, large_steps) = measured_receipt_query(&storage, &scope, Some(selection)).await;
        assert_eq!(large, small);
        // Allow fixed query overhead, but not a scope scan that returns the same row.
        assert!(
            large_steps <= selected_steps + 64,
            "selected VM work grew from {selected_steps} to {large_steps}"
        );
        let (empty, large_empty_steps) = measured_receipt_query(&storage, &scope, Some(&[])).await;
        assert!(empty.is_empty());
        assert!(
            large_empty_steps <= empty_steps + 64,
            "empty selection VM work grew from {empty_steps} to {large_empty_steps}"
        );
        // A full-scope query is the positive control for the same real observer.
        let (all, full_steps) = measured_receipt_query(&storage, &scope, None).await;
        assert_eq!(all.len(), 513);
        assert!(all.contains(&selected));
        assert!(
            full_steps > large_steps * 10 && full_steps > large_empty_steps * 10,
            "full scope must expose greater work: full={full_steps}, selected={large_steps}, empty={large_empty_steps}"
        );
    }

    #[tokio::test]
    async fn scoped_metadata_reads_ignore_corrupt_siblings_but_full_reads_refuse_them() {
        let storage = legacy_store(false).await;
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("metadata schema");
        storage.conn.execute_batch(
            "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
             VALUES('artifact','hylla.work','main','hylla.work@main/card/target','work.card','target',0,'{}');
             INSERT INTO work_current_receipts(scope_kind,artifact_id,branch,id,uuid,item,recipient,stage,at)
             VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','00000000-0000-4000-8000-000000000001','hylla.work@main/card/target','reader','received','2026-11-05T00:00:00Z'),
                   ('artifact','hylla.work','main','hylla.work@main/receipt/broken','not-a-uuid','hylla.work@main/card/target','foreign','received','not-a-time');"
        ).await.expect("valid own receipt and corrupt sibling");
        let scope =
            Scope::Artifact(hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"));
        let item = hylla_model::NodeIdBuilder::new(
            &hylla_model::ArtifactRef::new("hylla.work", "main").expect("artifact"),
        )
        .segment("card")
        .segment("target")
        .build();
        let before = storage.high_water(&scope).await.expect("graph clock");
        let own = storage
            .work_receipts_metadata(&scope, std::slice::from_ref(&item), &["reader".into()])
            .await
            .expect("recipient-scoped privacy");
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].recipient, "reader");
        let (pin, selected) = storage
            .work_receipts_metadata_at_current_pin(
                &scope,
                Some(before),
                Some(std::slice::from_ref(&item)),
                &["reader".into()],
            )
            .await
            .expect("atomic selected control");
        assert_eq!(pin, before);
        assert_eq!(selected.unwrap().receipts, own);
        assert!(
            storage
                .work_receipts_metadata_at_current_pin(
                    &scope,
                    Some(before),
                    Some(std::slice::from_ref(&item)),
                    &["foreign".into()]
                )
                .await
                .is_err(),
            "selected corruption must fail in the atomic read too"
        );
        let (_, stale) = storage
            .work_receipts_metadata_at_current_pin(
                &scope,
                Some(hylla_model::Snapshot::new(
                    before.value() + hylla_model::Snapshot::SCALE,
                )),
                None,
                &[],
            )
            .await
            .expect("stale pin refuses metadata without reading corrupt siblings");
        assert!(stale.is_none());
        assert!(
            storage
                .work_receipts_metadata(&scope, std::slice::from_ref(&item), &[])
                .await
                .is_err(),
            "explicit full item read validates the corrupt sibling"
        );
        assert!(
            storage
                .work_receipts_metadata(&scope, std::slice::from_ref(&item), &["foreign".into()])
                .await
                .is_err(),
            "a selected corrupt recipient fails"
        );
        assert!(
            storage.work_current_metadata(&scope).await.is_err(),
            "full metadata read validates all recipients"
        );
        assert_eq!(
            storage
                .high_water(&scope)
                .await
                .expect("unchanged graph clock"),
            before
        );
    }

    #[tokio::test]
    async fn legacy_source_coverage_accepts_disjoint_edges_without_requiring_the_gap() {
        source_window_case(
            &[(1, Some(3)), (5, Some(7))],
            &[(1, Some(3)), (5, Some(7))],
            true,
        )
        .await;
    }

    #[tokio::test]
    async fn legacy_source_coverage_rejects_open_edge_with_finite_source_tail() {
        source_window_case(&[(1, Some(3))], &[(1, None)], false).await;
    }

    #[tokio::test]
    async fn legacy_source_coverage_accepts_overcoverage_and_ignores_nonoverlapping_bad_versions() {
        source_window_case(&[(0, Some(6))], &[(1, Some(5))], true).await;
        let storage = legacy_store(false).await;
        storage.conn.execute_batch(
            r#"INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
               VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','work.receipt','history',1000000,5000000,'{"author":"reader","receipt":{"to":"reader","stage":"received","at":"2026-11-05T00:00:00Z"}}'),
                     ('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','work.comment','history',5000000,6000000,'not-json');
               INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end)
               VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','hylla.work@main/card/target','dependency','receipt_of','fixture',1.0,'deterministic',1000000,5000000);"#,
        ).await.expect("nonoverlapping corrupt source version");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("nonoverlapping source is not validated as a receipt");
    }

    #[tokio::test]
    async fn legacy_source_windows_require_complete_local_coverage_before_cutover() {
        for (windows, accepted) in [
            (vec![(1, Some(3)), (3, Some(5))], true),
            (vec![(1, Some(5))], true),
            (vec![(0, Some(6))], true),
            (vec![(1, Some(2)), (3, Some(5))], false),
            (vec![(2, Some(5))], false),
            (vec![(1, Some(4))], false),
            (vec![], false),
        ] {
            let storage = legacy_store(false).await;
            storage.conn.with_conn(move |conn| {
                for &(start, end) in &windows {
                    conn.execute(
                        "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                         VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','work.receipt','history',?,?,?)",
                        rusqlite::params![start * 1_000_000, end.map(|end| end * 1_000_000),
                            r#"{"uuid":"00000000-0000-4000-8000-000000000001","author":"reader","receipt":{"to":"reader","stage":"received","at":"2026-11-05T00:00:00Z"}}"#],
                    )?;
                }
                conn.execute_batch(
                    "INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end)
                     VALUES('artifact','hylla.work','main','hylla.work@main/receipt/hylla%2Ework@main%2Fcard%2Ftarget.reader.received','hylla.work@main/card/target','dependency','receipt_of','fixture',1.0,'deterministic',1000000,5000000);",
                )?;
                Ok::<(), SqliteError>(())
            }).await.expect("premigration source windows");
            for _ in 0..2 {
                assert_eq!(storage.ensure_work_receipt_schema().await.is_ok(), accepted);
                if !accepted {
                    assert_eq!(
                        scalar(
                            &storage,
                            "SELECT count(from_id) FROM edges WHERE artifact_id='hylla.work'"
                        )
                        .await,
                        1
                    );
                    assert_eq!(scalar(&storage, "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_current_metadata')").await, 0);
                }
            }
        }
    }

    #[tokio::test]
    async fn metadata_migration_rolls_back_when_an_existing_vector_table_is_malformed() {
        let storage = legacy_store(false).await;
        storage
            .conn
            .execute_batch("CREATE TABLE node_embeddings(unexpected TEXT)")
            .await
            .expect("malformed schema fixture");
        assert!(storage.ensure_work_receipt_schema().await.is_err());
        assert_eq!(
            scalar(
                &storage,
                "SELECT count(node_id) FROM nodes WHERE artifact_id='hylla.work'"
            )
            .await,
            1
        );
        assert_eq!(
            scalar(
                &storage,
                "SELECT count(floor) FROM graph_high_water_floors WHERE artifact_id='hylla.work'"
            )
            .await,
            0
        );
        assert_eq!(scalar(&storage, "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_current_metadata')").await, 0);
    }
}
