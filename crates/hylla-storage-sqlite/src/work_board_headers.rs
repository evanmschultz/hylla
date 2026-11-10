//! Current board headers, maintained inside the graph/metadata writer's transaction.
//! Graph-native facts come from the graph writer; aliases require settings participation.

use hylla_model::{NodeId, Scope};
use hylla_storage::{WorkBoardHeader, WorkBoardHeaderFeed};
use rusqlite::OptionalExtension;
use rusqlite::{Connection, params_from_iter, types::Value};

use crate::{SqliteError, SqliteStorage, scope_columns};

const FIELDS: &[&str] = &[
    "uuid",
    "card_id",
    "card_version",
    "title",
    "run_id",
    "step_key",
    "column_name",
    "parent_id",
    "author",
    "pinned",
    "archived",
    "deleted",
    "kind",
    "colour",
    "created_seq",
    "topped_seq",
    "updated_seq",
    "touched_seq",
    "activity_seq",
    "manual_order_key",
    "manual_order_seq",
    "comment_count",
    "open_question_count",
    "last_other_comment_seq",
    "last_open_question_seq",
    "attachment_count",
    "unreceived_count",
    "last_change",
];

fn invalid(reason: impl Into<String>) -> SqliteError {
    SqliteError::CorruptRow(reason.into())
}

fn require_transaction(conn: &Connection) -> Result<(), SqliteError> {
    if conn.is_autocommit() {
        return Err(invalid(
            "board header maintenance requires the caller's transaction",
        ));
    }
    Ok(())
}

/// Creates only the physical schema. The caller must backfill before exposing
/// the feed; alias repair uses the retained settings participant's fence.
pub fn ensure_schema(conn: &Connection) -> Result<(), SqliteError> {
    migrate_schema(conn).map(|_| ())
}

/// The caller must reconstruct existing rows when columns are added, before commit.
pub(crate) fn migrate_schema(conn: &Connection) -> Result<bool, SqliteError> {
    require_transaction(conn)?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS work_board_headers (
        uuid TEXT NOT NULL UNIQUE,
        scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
        card_id TEXT NOT NULL, card_version TEXT NOT NULL,
        title TEXT, run_id TEXT, step_key TEXT, column_name TEXT, parent_id TEXT,
        author TEXT NOT NULL,
        pinned INTEGER NOT NULL CHECK(pinned IN (0,1)),
        archived INTEGER NOT NULL CHECK(archived IN (0,1)),
        deleted INTEGER NOT NULL CHECK(deleted IN (0,1)),
        kind TEXT, colour TEXT,
        created_seq INTEGER NOT NULL CHECK(created_seq>=0),
        topped_seq INTEGER NOT NULL CHECK(topped_seq>=0),
        updated_seq INTEGER NOT NULL CHECK(updated_seq>=0),
        touched_seq INTEGER NOT NULL CHECK(touched_seq>=0),
        activity_seq INTEGER NOT NULL CHECK(activity_seq>=0),
        manual_order_key INTEGER CHECK(manual_order_key>=0), manual_order_seq INTEGER CHECK(manual_order_seq>=0),
        comment_count INTEGER NOT NULL CHECK(comment_count>=0),
        open_question_count INTEGER NOT NULL CHECK(open_question_count>=0),
        last_other_comment_seq INTEGER CHECK(last_other_comment_seq>=0),
        last_open_question_seq INTEGER CHECK(last_open_question_seq>=0),
        attachment_count INTEGER NOT NULL CHECK(attachment_count>=0),
        unreceived_count INTEGER NOT NULL CHECK(unreceived_count>=0),
        last_change INTEGER NOT NULL CHECK(last_change>=0),
        CHECK((manual_order_key IS NULL)=(manual_order_seq IS NULL)),
        PRIMARY KEY(scope_kind,artifact_id,branch,card_id));
        CREATE INDEX IF NOT EXISTS idx_work_board_headers_change
        ON work_board_headers(scope_kind,artifact_id,branch,last_change,card_id);")?;
    let columns = conn
        .prepare("PRAGMA table_info(work_board_headers)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let mut changed = false;
    for column in ["last_other_comment_seq", "last_open_question_seq"] {
        if !columns.contains(column) {
            conn.execute_batch(&format!(
                "ALTER TABLE work_board_headers ADD COLUMN {column} INTEGER CHECK({column}>=0)"
            ))?;
            changed = true;
        }
    }
    Ok(changed)
}

/// Graph-table triggers cover every SQLite writer, including working-band recovery.
/// The clock survives deletion of the last run, so an empty replacement is observable.
pub(crate) fn ensure_run_schema(conn: &Connection) -> Result<(), SqliteError> {
    require_transaction(conn)?;
    conn.execute_batch(concat!(
        "CREATE TABLE IF NOT EXISTS work_run_revision (
            uuid TEXT NOT NULL UNIQUE ",
        hylla_sqlite::uuid_v4_default!(),
        ",
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK(typeof(revision)='integer' AND revision>=0),
            PRIMARY KEY(scope_kind,artifact_id,branch));
         CREATE INDEX IF NOT EXISTS idx_work_run_identity ON nodes
            (scope_kind,artifact_id,branch,node_id) WHERE kind='work.run';
         DROP TRIGGER IF EXISTS work_run_revision_INSERT;
         DROP TRIGGER IF EXISTS work_run_revision_DELETE;
         DROP TRIGGER IF EXISTS work_run_revision_UPDATE_OLD;
         DROP TRIGGER IF EXISTS work_run_revision_UPDATE_NEW;"
    ))?;
    let index_sql = "CREATE INDEX idx_work_run_current ON nodes (scope_kind,artifact_id,branch,node_id,version_start) WHERE kind='work.run'";
    let held_index: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='index' AND name='idx_work_run_current'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if held_index.as_deref() != Some(index_sql) {
        conn.execute_batch(&format!(
            "DROP INDEX IF EXISTS idx_work_run_current; {index_sql}"
        ))?;
    }
    // A scope's pin also moves through edges and the retained high-water floor.
    // Only a committed/working mode change can change another identity's selection.
    for table in ["nodes", "edges", "graph_high_water_floors"] {
        for event in ["INSERT", "DELETE", "UPDATE"] {
            let sides: &[&str] = match event {
                "INSERT" => &["NEW"],
                "DELETE" => &["OLD"],
                _ => &["OLD", "NEW"],
            };
            for side in sides {
                let name = format!("work_run_selection_{table}_{event}_{side}");
                let changed = run_selection_changed_sql(table, event, side);
                // SQLite stores the CREATE text as written, without the
                // terminating semicolon, so the compare is exact.
                let trigger_sql = format!(
                    "CREATE TRIGGER {name} BEFORE {event} ON {table}
                     WHEN ({changed})
                     BEGIN INSERT INTO work_run_revision(scope_kind,artifact_id,branch,revision)
                     VALUES({side}.scope_kind,{side}.artifact_id,{side}.branch,1)
                     ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET revision=revision+1; END"
                );
                // A current trigger is left alone: rewriting it on every open
                // writes the schema, which fails on a read-only file and
                // costs every open a schema change.
                let held: Option<String> = conn
                    .query_row(
                        "SELECT sql FROM sqlite_schema WHERE type='trigger' AND name=?1",
                        [&name],
                        |row| row.get(0),
                    )
                    .optional()?;
                if held.as_deref() != Some(trigger_sql.as_str()) {
                    conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}; {trigger_sql};"))?;
                }
            }
        }
    }
    Ok(())
}

fn same_scope_sql(left: &str, right: &str) -> String {
    format!(
        "{left}.scope_kind={right}.scope_kind AND {left}.artifact_id={right}.artifact_id AND {left}.branch={right}.branch"
    )
}

/// Mirrors `At(pin)`, including committed-successor suppression of working closes.
fn run_at_sql(row: &str, pin: &str, successors: &str) -> String {
    let scale = hylla_model::Snapshot::SCALE;
    format!(
        "{row}.version_start<={pin} AND (
          ({pin}%{scale}<>0 AND ({row}.version_end IS NULL OR {row}.version_end>{pin}))
          OR ({pin}%{scale}=0 AND ({row}.version_start<{scale} OR {row}.version_start%{scale}=0)
            AND ({row}.version_end IS NULL OR ({row}.version_end>{pin} AND {row}.version_end%{scale}=0)
              OR ({row}.version_end>={scale} AND {row}.version_end%{scale}<>0 AND NOT EXISTS (
                SELECT 1 FROM {successors} successor WHERE successor.node_id={row}.node_id
                AND successor.version_start>{row}.version_start AND successor.version_start<={pin}
                AND successor.version_start%{scale}=0)))))"
    )
}

/// BEFORE triggers compare real selection with a hypothetical single-row write.
/// Identity history seeks the graph primary key; other identities are considered
/// only when the scope pin changes between committed and working interpretation.
fn run_selection_changed_sql(table: &str, event: &str, side: &str) -> String {
    let scale = hylla_model::Snapshot::SCALE;
    let has_old = event != "INSERT";
    let has_new = event != "DELETE";
    let scoped = same_scope_sql("held", side);
    let old_key = match table {
        "nodes" => "held.node_id=OLD.node_id AND held.version_start=OLD.version_start",
        "edges" => {
            "held.from_id=OLD.from_id AND held.to_id=OLD.to_id AND held.edge_family=OLD.edge_family AND held.relation_kind=OLD.relation_kind AND held.version_start=OLD.version_start"
        }
        _ => "1",
    };
    let excluded = if has_old {
        format!(" AND NOT ({} AND {old_key})", same_scope_sql("held", "OLD"))
    } else {
        // The graph writer upserts an existing window through INSERT ... UPDATE.
        // Treat the proposed row as its replacement, never an ambiguous tie.
        format!(
            " AND NOT ({} AND {})",
            same_scope_sql("held", "NEW"),
            old_key.replace("OLD.", "NEW.")
        )
    };
    let watermark = |after: bool| {
        ["nodes", "edges", "graph_high_water_floors"].map(|source| {
            let endpoint = if source == "graph_high_water_floors" { "floor" } else { "COALESCE(version_end,version_start)" };
            let without_old = if after && source == table { excluded.as_str() } else { "" };
            let mut sql = format!("COALESCE((SELECT {endpoint} FROM {source} held WHERE {scoped}{without_old} ORDER BY {endpoint} DESC LIMIT 1),0)");
            if after && source == table && has_new {
                let new_endpoint = if source == "graph_high_water_floors" { "NEW.floor" } else { "COALESCE(NEW.version_end,NEW.version_start)" };
                sql = format!("MAX({sql},CASE WHEN {} THEN {new_endpoint} ELSE 0 END)", same_scope_sql("NEW", side));
            }
            sql
        }).join(",")
    };
    let columns = "node_id,kind,name,content,version_start,version_end";
    let before = format!(
        "SELECT {columns} FROM nodes held WHERE {scoped} AND held.node_id=candidate.node_id"
    );
    let after = if table == "nodes" {
        let mut sql = format!("{before}{excluded}");
        if has_new {
            sql.push_str(&format!(" UNION ALL SELECT NEW.node_id,NEW.kind,NEW.name,NEW.content,NEW.version_start,NEW.version_end WHERE {} AND NEW.node_id=candidate.node_id", same_scope_sql("NEW", side)));
        }
        sql
    } else {
        before.clone()
    };
    let selected = |rows: &str, pin: &str| {
        let at = run_at_sql("selected", pin, "identity_rows");
        // Malformed payloads stay distinguishable so the next feed fails loudly.
        // Decode the display fields, not the JSON envelope or storage UUID.
        format!("(WITH identity_rows AS MATERIALIZED ({rows})
            SELECT json_array(selected.node_id,
                replace(replace(replace(selected.name,'%2F','/'),'%3A',':'),'%25','%'),
                CASE WHEN json_valid(selected.content) THEN json_extract(selected.content,'$.body') ELSE selected.content END)
            FROM identity_rows selected WHERE selected.kind='work.run' AND {at}
            ORDER BY selected.version_start DESC LIMIT 1)")
    };
    let identities = if table == "nodes" {
        [has_old.then_some("OLD"), has_new.then_some("NEW")]
            .into_iter()
            .flatten()
            .map(|row| {
                format!(
                    "SELECT {row}.node_id AS node_id WHERE {}",
                    same_scope_sql(row, side)
                )
            })
            .collect::<Vec<_>>()
            .join(" UNION ")
    } else {
        "SELECT NULL AS node_id WHERE 0".into()
    };
    let all = format!(
        "SELECT DISTINCT node_id FROM nodes held INDEXED BY idx_work_run_identity
        WHERE {scoped} AND kind='work.run' UNION {identities}"
    );
    let differs = |candidates: &str| {
        format!(
            "EXISTS (SELECT 1 FROM ({candidates}) candidate WHERE {} IS NOT {})",
            selected(&before, "pin.before"),
            selected(&after, "pin.after")
        )
    };
    let introduces_run = if table == "nodes" && has_new {
        format!("NEW.kind='work.run' AND {}", same_scope_sql("NEW", side))
    } else {
        "0".into()
    };
    // Without run history or a proposed run, no pin can select a run. CASE
    // avoids the watermark and identity work without excluding non-run successors.
    format!(
        "SELECT CASE WHEN ({introduces_run}) OR EXISTS (
            SELECT 1 FROM nodes held INDEXED BY idx_work_run_identity
            WHERE {scoped} AND kind='work.run')
        THEN (WITH pin AS MATERIALIZED (SELECT MAX({}) AS before,MAX({}) AS after)
        SELECT CASE WHEN (before%{scale}=0) IS NOT (after%{scale}=0)
          THEN {} ELSE {} END FROM pin) ELSE 0 END",
        watermark(false),
        watermark(true),
        differs(&all),
        differs(&identities)
    )
}

fn checked(row: &WorkBoardHeader) -> Result<(), SqliteError> {
    hylla_storage::validate_work_embedding_uuid(&row.uuid).map_err(|e| invalid(e.to_string()))?;
    hylla_storage::validate_work_embedding_uuid(&row.card_version)
        .map_err(|e| invalid(e.to_string()))?;
    if row.author.trim().is_empty()
        || row.author.trim() != row.author
        || row.author.chars().any(char::is_control)
        || [
            row.created_seq,
            row.topped_seq,
            row.updated_seq,
            row.touched_seq,
            row.activity_seq,
        ]
        .iter()
        .any(|s| s.value() < 0)
        || [
            row.comment_count,
            row.open_question_count,
            row.attachment_count,
            row.unreceived_count,
            row.last_change,
        ]
        .iter()
        .any(|n| *n < 0)
        || row.manual_order_key.is_some() != row.manual_order_seq.is_some()
        || row.manual_order_key.is_some_and(|n| n < 0)
        || row.manual_order_seq.is_some_and(|s| s.value() < 0)
        || row.last_other_comment_seq.is_some_and(|s| s.value() < 0)
        || row.last_open_question_seq.is_some_and(|s| s.value() < 0)
    {
        return Err(invalid(format!("invalid board header {}", row.card_id)));
    }
    Ok(())
}

fn projection() -> String {
    // SQLite booleans must remain JSON booleans for the typed boundary.
    FIELDS
        .iter()
        .map(|field| {
            if matches!(*field, "pinned" | "archived" | "deleted") {
                format!("'{field}',json(CASE {field} WHEN 1 THEN 'true' ELSE 'false' END)")
            } else {
                format!("'{field}',{field}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn decode(text: &str) -> Result<WorkBoardHeader, SqliteError> {
    let row = serde_json::from_str(text).map_err(|e| invalid(e.to_string()))?;
    checked(&row)?;
    Ok(row)
}

pub(crate) fn get(
    conn: &Connection,
    scope: &Scope,
    card: &NodeId,
) -> Result<Option<WorkBoardHeader>, SqliteError> {
    let (kind, artifact, branch) = scope_columns(scope);
    let text: Option<String> = conn.query_row(&format!(
        "SELECT json_object({}) FROM work_board_headers WHERE scope_kind=? AND artifact_id=? AND branch=? AND card_id=?", projection()
    ), (kind, artifact, branch, card.as_str()), |row| row.get(0)).optional()?;
    text.as_deref().map(decode).transpose()
}

pub(crate) fn get_many(
    conn: &Connection,
    scope: &Scope,
    cards: &std::collections::BTreeSet<NodeId>,
) -> Result<std::collections::BTreeMap<NodeId, WorkBoardHeader>, SqliteError> {
    let mut held = std::collections::BTreeMap::new();
    if cards.is_empty() {
        return Ok(held);
    }
    let (kind, artifact, branch) = scope_columns(scope);
    let ids = serde_json::to_string(cards).map_err(|e| invalid(e.to_string()))?;
    let mut stmt = conn.prepare_cached(&format!(
        "SELECT json_object({}) FROM work_board_headers WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND card_id IN (SELECT value FROM json_each(?4))", projection()
    ))?;
    let mut rows = stmt.query((kind, artifact, branch, ids))?;
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        let header = decode(&text)?;
        held.insert(header.card_id.clone(), header);
    }
    Ok(held)
}

pub(crate) fn changed_from_held(
    proposed: &[WorkBoardHeader],
    held: &std::collections::BTreeMap<NodeId, WorkBoardHeader>,
) -> Result<Vec<WorkBoardHeader>, SqliteError> {
    let mut seen = std::collections::BTreeSet::new();
    let mut changed = Vec::new();
    for input in proposed {
        checked(input)?;
        if !seen.insert(&input.card_id) {
            return Err(invalid("duplicate proposed board header"));
        }
        let mut candidate = input.clone();
        if let Some(held) = held.get(&input.card_id) {
            candidate.uuid.clone_from(&held.uuid);
            candidate.last_change = held.last_change;
            if candidate == *held {
                continue;
            }
        }
        changed.push(candidate);
    }
    Ok(changed)
}

pub(crate) fn bump_revision(conn: &Connection, scope: &Scope) -> Result<i64, SqliteError> {
    require_transaction(conn)?;
    let next = revision(conn, scope)?
        .checked_add(1)
        .ok_or_else(|| invalid("Work metadata revision overflow"))?;
    let (kind, artifact, branch) = scope_columns(scope);
    if conn.execute("UPDATE work_current_metadata SET revision=? WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1",
        (next, kind, artifact, branch))? != 1 {
        return Err(invalid("Work metadata scope is not initialized"));
    }
    Ok(next)
}

pub(crate) fn revision(conn: &Connection, scope: &Scope) -> Result<i64, SqliteError> {
    let (kind, artifact, branch) = scope_columns(scope);
    let revision: i64 = conn.query_row(
        "SELECT revision FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1",
        (kind, artifact, branch), |row| row.get(0),
    )?;
    if revision < 0 {
        return Err(invalid("negative Work metadata revision"));
    }
    Ok(revision)
}

/// Returns only actual value changes. Row UUID and last_change are storage
/// identity/bookkeeping, so regenerated input UUIDs do not cause false changes.
/// The caller must use this result in the same transaction as `upsert_changed`.
pub fn changed_rows(
    conn: &Connection,
    scope: &Scope,
    proposed: &[WorkBoardHeader],
) -> Result<Vec<WorkBoardHeader>, SqliteError> {
    require_transaction(conn)?;
    let cards = proposed
        .iter()
        .map(|header| header.card_id.clone())
        .collect();
    changed_from_held(proposed, &get_many(conn, scope, &cards)?)
}

/// Stamps changed rows with the caller's already-bumped metadata revision. This
/// permits graph, receipt and header changes to share exactly one clock bump.
/// `changed` must come from `changed_rows` within this same writer transaction.
pub fn upsert_changed(
    conn: &Connection,
    scope: &Scope,
    changed: &[WorkBoardHeader],
    at_revision: i64,
) -> Result<Vec<NodeId>, SqliteError> {
    require_transaction(conn)?;
    if revision(conn, scope)? != at_revision {
        return Err(invalid("board header revision differs from metadata clock"));
    }
    let (kind, artifact, branch) = scope_columns(scope);
    let columns = FIELDS.join(",");
    let placeholders = vec!["?"; FIELDS.len() + 3].join(",");
    let updates = FIELDS
        .iter()
        .filter(|f| !matches!(**f, "uuid" | "card_id"))
        .map(|f| format!("{f}=excluded.{f}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = conn.prepare(&format!(
        "INSERT INTO work_board_headers(scope_kind,artifact_id,branch,{columns}) VALUES({placeholders}) ON CONFLICT(scope_kind,artifact_id,branch,card_id) DO UPDATE SET {updates}"
    ))?;
    let mut ids = Vec::new();
    for row in changed {
        checked(row)?;
        if row.last_change > at_revision {
            return Err(invalid("board header stamp would rewind"));
        }
        let object = serde_json::to_value(row).map_err(|e| invalid(e.to_string()))?;
        let mut values = vec![
            Value::Text(kind.into()),
            Value::Text(artifact.into()),
            Value::Text(branch.into()),
        ];
        for field in FIELDS {
            values.push(if *field == "last_change" {
                Value::Integer(at_revision)
            } else {
                match &object[*field] {
                    serde_json::Value::Null => Value::Null,
                    serde_json::Value::String(s) => Value::Text(s.clone()),
                    serde_json::Value::Bool(b) => Value::Integer(i64::from(*b)),
                    serde_json::Value::Number(n) => Value::Integer(
                        n.as_i64()
                            .ok_or_else(|| invalid("header integer out of range"))?,
                    ),
                    _ => return Err(invalid("invalid typed header field encoding")),
                }
            });
        }
        stmt.execute(params_from_iter(values))?;
        ids.push(row.card_id.clone());
    }
    Ok(ids)
}

/// Header-only maintenance. A larger graph/receipt transaction should instead
/// use `changed_rows`, bump its existing clock once, then `upsert_changed`.
pub fn maintain(
    conn: &Connection,
    scope: &Scope,
    proposed: &[WorkBoardHeader],
) -> Result<Vec<NodeId>, SqliteError> {
    let changed = changed_rows(conn, scope, proposed)?;
    if changed.is_empty() {
        return Ok(Vec::new());
    }
    let next = revision(conn, scope)?
        .checked_add(1)
        .ok_or_else(|| invalid("Work metadata revision overflow"))?;
    let (kind, artifact, branch) = scope_columns(scope);
    if conn.execute("UPDATE work_current_metadata SET revision=? WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1",
        (next, kind, artifact, branch))? != 1 {
        return Err(invalid("Work metadata scope is not initialized"));
    }
    upsert_changed(conn, scope, &changed, next)
}

fn feed_sql() -> String {
    format!(
        "SELECT json_object({}) FROM work_board_headers INDEXED BY idx_work_board_headers_change WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND last_change>?4 AND last_change<=?5 ORDER BY last_change,card_id",
        projection()
    )
}

pub(crate) fn feed(
    conn: &Connection,
    scope: &Scope,
    after: Option<i64>,
) -> Result<WorkBoardHeaderFeed, SqliteError> {
    feed_with_runs(conn, scope, after, None)
}

pub(crate) fn feed_with_runs(
    conn: &Connection,
    scope: &Scope,
    after: Option<i64>,
    held_runs_revision: Option<i64>,
) -> Result<WorkBoardHeaderFeed, SqliteError> {
    require_transaction(conn)?;
    let (kind, artifact, branch) = scope_columns(scope);
    let runs_revision: i64 = conn.query_row(
        "SELECT revision FROM work_run_revision WHERE scope_kind=? AND artifact_id=? AND branch=?",
        (kind, artifact, branch), |row| row.get(0),
    ).optional()?.unwrap_or(0);
    let graph_pin = crate::reads::scope_high_water(conn, kind, artifact, branch, None)?;
    let runs = if held_runs_revision == Some(runs_revision) {
        None
    } else {
        let at = run_at_sql("nodes", "?4", "identity_rows");
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT node_id,name,content FROM nodes INDEXED BY idx_work_run_current
             WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND kind='work.run'
              AND (WITH identity_rows AS (
                SELECT node_id,version_start FROM nodes successor
                WHERE successor.scope_kind=nodes.scope_kind AND successor.artifact_id=nodes.artifact_id
                  AND successor.branch=nodes.branch AND successor.node_id=nodes.node_id)
                SELECT {at})
             ORDER BY node_id,version_start"
        ))?;
        let mut rows = stmt.query((kind, artifact, branch, graph_pin.value()))?;
        let mut runs = std::collections::BTreeMap::new();
        while let Some(row) = rows.next()? {
            let id = crate::reads::parse_node_id(&row.get::<_, String>(0)?)?;
            runs.insert(id, (row.get::<_, String>(1)?, row.get::<_, String>(2)?));
        }
        Some(
            runs.into_iter()
                .map(|(id, (key, payload))| (id, key, payload))
                .collect(),
        )
    };
    let revision = revision(conn, scope)?;
    if after.is_some_and(|after| after < 0 || after > revision) {
        return Err(invalid(
            "board header cursor is outside the metadata revision range",
        ));
    }
    let mut stmt = conn.prepare(&feed_sql())?;
    let mut rows = stmt.query((kind, artifact, branch, after.unwrap_or(-1), revision))?;
    let store_id = conn.query_row(
        "SELECT uuid FROM work_current_metadata WHERE scope_kind=? AND artifact_id=? AND branch=? AND format=1",
        (kind, artifact, branch), |row| row.get(0),
    )?;
    let mut result = WorkBoardHeaderFeed {
        store_id,
        graph_pin,
        revision,
        runs_revision,
        runs,
        headers: Vec::new(),
        tombstones: Vec::new(),
    };
    while let Some(row) = rows.next()? {
        let text: String = row.get(0)?;
        let header = decode(&text)?;
        if header.deleted {
            result.tombstones.push(header);
        } else {
            result.headers.push(header);
        }
    }
    Ok(result)
}

impl SqliteStorage {
    pub async fn work_board_header_capture(
        &self,
        scope: &Scope,
        card: &NodeId,
    ) -> Result<hylla_storage::WorkBoardHeaderCapture, SqliteError> {
        let participant = self
            .board_header_settings
            .get()
            .ok_or(SqliteError::BoardHeaderFenceRequired)?;
        participant
            .header_capture(self.conn.publication_seam(), scope.clone(), card.clone())
            .await
    }

    pub async fn work_board_header_feed(
        &self,
        scope: &Scope,
        after_revision: Option<i64>,
    ) -> Result<WorkBoardHeaderFeed, SqliteError> {
        let participant = self
            .board_header_settings
            .get()
            .ok_or(SqliteError::BoardHeaderFenceRequired)?;
        participant
            .header_feed(self.conn.publication_seam(), scope.clone(), after_revision)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ArtifactRef, NodeIdBuilder, Snapshot};

    fn scope() -> Scope {
        Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap())
    }

    fn header(key: &str, ordinal: usize) -> WorkBoardHeader {
        WorkBoardHeader {
            uuid: format!("00000000-0000-4000-8000-{ordinal:012x}"),
            card_id: NodeIdBuilder::new(&ArtifactRef::new("hylla.work", "main").unwrap())
                .segment("card")
                .segment(key)
                .build(),
            card_version: format!("00000000-0000-4000-9000-{ordinal:012x}"),
            title: Some(key.into()),
            run_id: None,
            step_key: None,
            column_name: Some("Running".into()),
            parent_id: None,
            author: "builder".into(),
            pinned: false,
            archived: false,
            deleted: false,
            kind: None,
            colour: None,
            created_seq: Snapshot::new(0),
            topped_seq: Snapshot::new(0),
            updated_seq: Snapshot::new(0),
            touched_seq: Snapshot::new(0),
            activity_seq: Snapshot::new(0),
            manual_order_key: None,
            manual_order_seq: None,
            comment_count: 0,
            open_question_count: 0,
            last_other_comment_seq: None,
            last_open_question_seq: None,
            attachment_count: 0,
            unreceived_count: 0,
            last_change: 0,
        }
    }

    async fn store() -> SqliteStorage {
        let settings = hylla_sqlite::Conn::open(|| {
            let conn = Connection::open_in_memory()?;
            conn.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)")?;
            Ok(conn)
        })
        .await
        .unwrap();
        let store = SqliteStorage::open_in_memory()
            .await
            .unwrap()
            .with_board_header_settings(crate::BoardHeaderSettings::new(settings, None))
            .unwrap();
        store.ensure_schema().await.unwrap();
        store.ensure_work_receipt_schema().await.unwrap();
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                ensure_schema(&tx)?;
                ensure_schema(&tx)?;
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        store
    }

    #[tokio::test]
    async fn unseen_sequences_round_trip_and_reject_negative_values() {
        let store = store().await;
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                let mut row = header("unseen", 1);
                row.last_other_comment_seq = Some(Snapshot::committed(2).unwrap());
                row.last_open_question_seq = Some(Snapshot::committed(3).unwrap());
                maintain(&tx, &scope(), std::slice::from_ref(&row))?;
                let saved = get(&tx, &scope(), &row.card_id)?.unwrap();
                assert_eq!(saved.last_other_comment_seq, row.last_other_comment_seq);
                assert_eq!(saved.last_open_question_seq, row.last_open_question_seq);
                for other in [false, true] {
                    let mut bad = row.clone();
                    if other {
                        bad.last_other_comment_seq = Some(Snapshot::new(-1));
                    } else {
                        bad.last_open_question_seq = Some(Snapshot::new(-1));
                    }
                    assert!(changed_rows(&tx, &scope(), &[bad]).is_err());
                }
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        let feed = store.work_board_header_feed(&scope(), None).await.unwrap();
        assert_eq!(
            feed.headers[0].last_other_comment_seq,
            Some(Snapshot::committed(2).unwrap())
        );
        assert_eq!(
            feed.headers[0].last_open_question_seq,
            Some(Snapshot::committed(3).unwrap())
        );
    }

    #[tokio::test]
    async fn dedicated_runs_revision_is_transactional_and_unchanged_never_queries_runs() {
        let store = store().await;
        store.conn.with_conn(|conn| {
            let tx = conn.transaction()?;
            ensure_run_schema(&tx)?;
            ensure_run_schema(&tx)?;
            let initial = feed_with_runs(&tx, &scope(), None, None)?;
            assert_eq!(initial.runs, Some(Vec::new()));
            let sql = "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                VALUES('artifact','hylla.work','main',?1,?2,?3,1000000,?4)";
            tx.execute(sql, ("hylla.work@main/run/orphan", "work.run", "orphan", "{\"body\":\"before\"}"))?;
            let added = feed_with_runs(&tx, &scope(), None, Some(initial.runs_revision))?;
            assert!(added.runs_revision > initial.runs_revision);
            assert_eq!(added.runs.as_ref().unwrap().len(), 1);
            for kind in ["work.comment", "work.card", "work.receipt"] {
                tx.execute(sql, (format!("hylla.work@main/{kind}/control"), kind, "control", "{}"))?;
            }
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(added.runs_revision))?.runs_revision, added.runs_revision);
            // The changed control must fail without the run index; the unchanged
            // path must still succeed, proving it never prepares the run query.
            tx.execute_batch("DROP INDEX idx_work_run_current")?;
            assert!(feed_with_runs(&tx, &scope(), None, Some(added.runs_revision))?.runs.is_none());
            assert!(feed_with_runs(&tx, &scope(), None, None).is_err());
            ensure_run_schema(&tx)?;
            tx.execute("UPDATE nodes SET content='{\"body\":\"after\"}' WHERE kind='work.run'", [])?;
            let rewritten = feed_with_runs(&tx, &scope(), None, Some(added.runs_revision))?;
            assert!(rewritten.runs_revision > added.runs_revision);
            assert_eq!(rewritten.runs.as_ref().unwrap()[0].2, "{\"body\":\"after\"}");
            tx.execute("UPDATE nodes SET version_end=2000000 WHERE kind='work.run'", [])?;
            let closed = feed_with_runs(&tx, &scope(), None, Some(rewritten.runs_revision))?;
            assert!(closed.runs_revision > rewritten.runs_revision);
            assert_eq!(closed.runs, Some(Vec::new()));
            tx.execute("UPDATE nodes SET version_end=NULL WHERE kind='work.run'", [])?;
            let reopened = feed_with_runs(&tx, &scope(), None, Some(closed.runs_revision))?;
            assert!(reopened.runs_revision > closed.runs_revision);
            assert_eq!(reopened.runs.as_ref().unwrap().len(), 1);
            tx.execute("UPDATE nodes SET version_start=2000001 WHERE kind='work.run'", [])?;
            let working = feed_with_runs(&tx, &scope(), None, Some(reopened.runs_revision))?;
            assert_eq!(working.runs_revision, reopened.runs_revision);
            assert_eq!(working.runs, None);
            tx.execute("UPDATE nodes SET version_start=3000000 WHERE kind='work.run'", [])?;
            let promoted = feed_with_runs(&tx, &scope(), None, Some(working.runs_revision))?;
            assert_eq!(promoted.runs_revision, working.runs_revision);
            assert_eq!(promoted.runs, None);
            tx.execute("DELETE FROM nodes WHERE kind='work.run'", [])?;
            let deleted = feed_with_runs(&tx, &scope(), None, Some(rewritten.runs_revision))?;
            assert!(deleted.runs_revision > rewritten.runs_revision);
            assert_eq!(deleted.runs, Some(Vec::new()));
            tx.rollback()?;
            let tx = conn.transaction()?;
            let restored = feed_with_runs(&tx, &scope(), None, None)?;
            assert_eq!(restored.runs_revision, initial.runs_revision);
            assert_eq!(restored.runs, Some(Vec::new()));
            tx.rollback()?;
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn run_clock_compares_selected_display_not_envelopes_or_hidden_history() {
        let store = store().await;
        store.conn.with_conn(|conn| {
            let tx = conn.transaction()?;
            let id = "hylla.work@main/run/selected";
            tx.execute("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                VALUES('artifact','hylla.work','main',?,'work.run','selected',3000000,'{\"body\":\"current\",\"author\":\"first\"}')", [id])?;
            let initial = feed_with_runs(&tx, &scope(), None, None)?;
            tx.execute("UPDATE nodes SET content='{\"author\":\"second\",\"body\":\"curr\\u0065nt\"}',uuid=lower(hex(randomblob(16))) WHERE node_id=?", [id])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(initial.runs_revision))?.runs, None);
            tx.execute("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                VALUES('artifact','hylla.work','main',?,'work.run','historical',1000000,2000001,'{\"body\":\"hidden\"}')", [id])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(initial.runs_revision))?.runs, None);
            tx.execute("UPDATE nodes SET content='{\"body\":\"still hidden\"}' WHERE node_id=? AND version_start=1000000", [id])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(initial.runs_revision))?.runs_revision, initial.runs_revision);
            tx.execute("UPDATE nodes SET version_start=3000001,content='{\"body\":\"working\"}' WHERE node_id=? AND version_start=3000000", [id])?;
            let working = feed_with_runs(&tx, &scope(), None, Some(initial.runs_revision))?;
            assert!(working.runs_revision > initial.runs_revision);
            assert_eq!(working.runs.as_ref().unwrap().len(), 1);
            assert_eq!(working.runs.as_ref().unwrap()[0].2, "{\"body\":\"working\"}");
            tx.execute("UPDATE nodes SET version_start=4000000 WHERE node_id=? AND version_start=3000001", [id])?;
            let promoted = feed_with_runs(&tx, &scope(), None, Some(working.runs_revision))?;
            assert_eq!(promoted.runs, None);
            // A closed non-run committed successor still suppresses a working close.
            tx.execute("INSERT INTO graph_high_water_floors(scope_kind,artifact_id,branch,floor)
                VALUES('artifact','hylla.work','main',5000000)
                ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET floor=excluded.floor", [])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(promoted.runs_revision))?.runs, None);
            tx.execute("UPDATE nodes SET kind='work.card',version_end=5000000 WHERE node_id=? AND version_start=4000000", [id])?;
            let hidden = feed_with_runs(&tx, &scope(), None, Some(promoted.runs_revision))?;
            assert_eq!(hidden.runs, Some(Vec::new()));
            tx.execute("DELETE FROM nodes WHERE node_id=? AND version_start=4000000", [id])?;
            let reverted = feed_with_runs(&tx, &scope(), None, Some(hidden.runs_revision))?;
            assert_eq!(reverted.runs.as_ref().unwrap().len(), 1);
            assert_eq!(reverted.runs.as_ref().unwrap()[0].2, "{\"body\":\"still hidden\"}");
            tx.rollback()?;
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn scope_pin_mode_change_invalidates_only_if_run_selection_changes() {
        let store = store().await;
        store.conn.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute_batch("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                VALUES('artifact','hylla.work','main','hylla.work@main/run/pin','work.run','pin',1000000,2000001,'{\"body\":\"committed\"}');
                INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                VALUES('artifact','hylla.work','main','hylla.work@main/run/pin','work.run','pin',2000001,'{\"body\":\"working\"}');")?;
            let working = feed_with_runs(&tx, &scope(), None, None)?;
            assert_eq!(working.runs.as_ref().unwrap()[0].2, "{\"body\":\"working\"}");
            tx.execute("INSERT INTO graph_high_water_floors(scope_kind,artifact_id,branch,floor)
                VALUES('artifact','hylla.work','main',3000000)
                ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET floor=excluded.floor", [])?;
            let committed = feed_with_runs(&tx, &scope(), None, Some(working.runs_revision))?;
            assert_eq!(committed.runs.as_ref().unwrap()[0].2, "{\"body\":\"committed\"}");
            tx.execute("UPDATE graph_high_water_floors SET floor=3000001 WHERE artifact_id='hylla.work'", [])?;
            let restored = feed_with_runs(&tx, &scope(), None, Some(committed.runs_revision))?;
            assert_eq!(restored.runs, working.runs);
            tx.execute("UPDATE graph_high_water_floors SET floor=3000002 WHERE artifact_id='hylla.work'", [])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(restored.runs_revision))?.runs, None);
            tx.execute("INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,algo_provenance,confidence,confidence_tier,version_start)
                VALUES('artifact','hylla.work','main','hylla.work@main/card/a','hylla.work@main/card/b','control','test',1.0,'high',4000000)", [])?;
            let edge_committed = feed_with_runs(&tx, &scope(), None, Some(restored.runs_revision))?;
            assert_eq!(edge_committed.runs, committed.runs);
            tx.execute("UPDATE edges SET version_start=4000001 WHERE edge_family='control'", [])?;
            let edge_working = feed_with_runs(&tx, &scope(), None, Some(edge_committed.runs_revision))?;
            assert_eq!(edge_working.runs, working.runs);
            tx.execute("DELETE FROM edges WHERE edge_family='control'", [])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(edge_working.runs_revision))?.runs, None);
            tx.rollback()?;
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn run_schema_replaces_stale_triggers_without_resetting_clock() {
        let store = store().await;
        store.conn.with_conn(|conn| {
            let tx = conn.transaction()?;
            tx.execute_batch("DROP TRIGGER work_run_selection_nodes_UPDATE_NEW;
                CREATE TRIGGER work_run_selection_nodes_UPDATE_NEW BEFORE UPDATE ON nodes
                BEGIN SELECT RAISE(ABORT,'stale run trigger'); END;
                CREATE TRIGGER work_run_revision_UPDATE_NEW AFTER UPDATE ON nodes
                BEGIN SELECT RAISE(ABORT,'legacy run trigger'); END;")?;
            ensure_run_schema(&tx)?;
            ensure_run_schema(&tx)?;
            tx.execute("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,content)
                VALUES('artifact','hylla.work','main','hylla.work@main/run/reopen','work.run','reopen',1000000,'{\"body\":\"same\"}')", [])?;
            let first = feed_with_runs(&tx, &scope(), None, None)?;
            ensure_run_schema(&tx)?;
            tx.execute("UPDATE nodes SET content='{\"body\":\"same\",\"author\":\"another\"}' WHERE kind='work.run'", [])?;
            assert_eq!(feed_with_runs(&tx, &scope(), None, Some(first.runs_revision))?.runs, None);
            tx.rollback()?;
            Ok(())
        }).await.unwrap();
    }

    fn run_triggers(conn: &Connection) -> Result<Vec<(String, String)>, SqliteError> {
        Ok(conn
            .prepare(
                "SELECT name, sql FROM sqlite_schema WHERE type='trigger'
                 AND name LIKE 'work\\_run\\_selection\\_%' ESCAPE '\\' ORDER BY name",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    /// A current schema needs no write, so a board file the user cannot
    /// write still opens, and an open never rewrites the schema.
    #[tokio::test]
    async fn a_current_run_schema_reopens_without_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.db");
        let open = || async {
            let store = SqliteStorage::open_local(&path).await.unwrap();
            store.use_write_ahead_log().await.unwrap();
            store
        };
        let first = open().await;
        first.ensure_schema().await.unwrap();
        let held = first
            .conn
            .with_conn(|conn| run_triggers(conn))
            .await
            .unwrap();
        assert_eq!(held.len(), 12, "every run selection trigger exists");
        let schema_version = |store: SqliteStorage| async move {
            store
                .conn
                .with_conn(|conn| {
                    Ok(conn.query_row("PRAGMA schema_version", [], |row| row.get::<_, i64>(0))?)
                })
                .await
                .unwrap()
        };
        let before = schema_version(first.clone()).await;
        first.ensure_schema().await.unwrap();
        let after = schema_version(first.clone()).await;
        assert_eq!(
            first
                .conn
                .with_conn(|conn| run_triggers(conn))
                .await
                .unwrap(),
            held
        );
        drop(first);

        let writable = std::fs::metadata(&path).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&path, locked).unwrap();
        let reopened = open().await;
        let read_only = reopened.ensure_schema().await;
        drop(reopened);
        std::fs::set_permissions(&path, writable).unwrap();
        assert!(
            after == before && read_only.is_ok(),
            "a current schema is not rewritten (schema_version {before} -> {after}) \
             and a read-only file with it opens ({read_only:?})"
        );
    }

    #[tokio::test]
    async fn empty_feed_and_cursor_bounds() {
        let store = store().await;
        let empty = store.work_board_header_feed(&scope(), None).await.unwrap();
        assert_eq!(empty.revision, 0);
        assert_eq!(empty.graph_pin, store.high_water(&scope()).await.unwrap());
        assert!(empty.headers.is_empty() && empty.tombstones.is_empty());
        assert!(
            store
                .work_board_header_feed(&scope(), Some(-1))
                .await
                .is_err()
        );
        assert!(
            store
                .work_board_header_feed(&scope(), Some(1))
                .await
                .is_err()
        );
        assert!(
            store
                .work_board_header_feed(&scope(), Some(0))
                .await
                .unwrap()
                .headers
                .is_empty()
        );
    }

    #[tokio::test]
    async fn one_change_noop_and_retained_tombstone_share_existing_clock() {
        let store = store().await;
        let pin = store.high_water(&scope()).await.unwrap();
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                let row = header("one", 1);
                assert_eq!(
                    maintain(&tx, &scope(), std::slice::from_ref(&row))?,
                    vec![row.card_id.clone()]
                );
                // A newly generated UUID alone is not a semantic change.
                let mut same = row.clone();
                same.uuid = header("one", 2).uuid;
                assert!(maintain(&tx, &scope(), &[same])?.is_empty());
                assert_eq!(revision(&tx, &scope())?, 1);
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        let first = store
            .work_board_header_feed(&scope(), Some(0))
            .await
            .unwrap();
        assert_eq!(first.headers.len(), 1);
        assert_eq!(first.headers[0].last_change, 1);
        assert_eq!(first.headers[0].uuid, header("one", 1).uuid);
        assert_eq!(first.graph_pin, pin);
        assert!(
            store
                .work_board_header_feed(&scope(), Some(1))
                .await
                .unwrap()
                .headers
                .is_empty()
        );
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                let mut row = header("one", 3);
                row.deleted = true;
                maintain(&tx, &scope(), &[row])?;
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        let delta = store
            .work_board_header_feed(&scope(), Some(1))
            .await
            .unwrap();
        assert_eq!(delta.revision, 2);
        assert!(delta.headers.is_empty());
        assert_eq!(delta.tombstones.len(), 1);
        assert_eq!(delta.tombstones[0].last_change, 2);
        assert_eq!(delta.tombstones[0].uuid, first.headers[0].uuid);
        assert_eq!(delta.graph_pin, pin);
        assert_eq!(
            store
                .work_board_header_feed(&scope(), None)
                .await
                .unwrap()
                .tombstones,
            delta.tombstones
        );
    }

    #[tokio::test]
    async fn revision_zero_backfill_and_caller_transaction_rollback() {
        let store = store().await;
        store
            .conn
            .with_conn(|conn| {
                assert!(
                    ensure_schema(conn).is_err(),
                    "schema must not commit independently"
                );
                let tx = conn.transaction()?;
                let changed = changed_rows(&tx, &scope(), &[header("backfill", 1)])?;
                upsert_changed(&tx, &scope(), &changed, 0)?;
                tx.commit()?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            store
                .work_board_header_feed(&scope(), None)
                .await
                .unwrap()
                .headers
                .len(),
            1
        );
        assert!(
            store
                .work_board_header_feed(&scope(), Some(0))
                .await
                .unwrap()
                .headers
                .is_empty()
        );
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                maintain(&tx, &scope(), &[header("rolled-back", 2)])?;
                tx.rollback()?;
                Ok(())
            })
            .await
            .unwrap();
        let all = store.work_board_header_feed(&scope(), None).await.unwrap();
        assert_eq!(all.revision, 0);
        assert_eq!(all.headers, vec![header("backfill", 1)]);
    }

    #[tokio::test]
    async fn changed_range_vm_work_does_not_follow_unchanged_headers() {
        let store = store().await;
        store
            .conn
            .with_conn(|conn| {
                let tx = conn.transaction()?;
                let mut costs = Vec::new();
                for population in [16, 4096] {
                    let proposed: Vec<_> = (0..population)
                        .map(|i| header(&format!("card-{i}"), i + 1))
                        .collect();
                    let changed = changed_rows(&tx, &scope(), &proposed)?;
                    upsert_changed(&tx, &scope(), &changed, 0)?;
                    let mut stmt = tx.prepare(&feed_sql())?;
                    let count = stmt
                        .query_map(("artifact", "hylla.work", "main", 0, 0), |r| {
                            r.get::<_, String>(0)
                        })?
                        .collect::<Result<Vec<_>, _>>()?
                        .len();
                    assert_eq!(count, 0);
                    costs.push((
                        stmt.get_status(rusqlite::StatementStatus::VmStep),
                        stmt.get_status(rusqlite::StatementStatus::FullscanStep),
                    ));
                }
                assert_eq!(
                    costs[0], costs[1],
                    "empty changed range must seek, not scan: {costs:?}"
                );
                assert_eq!(costs[1].1, 0);
                eprintln!("header feed empty range (VM, fullscan): {costs:?}");
                tx.rollback()?;
                Ok(())
            })
            .await
            .unwrap();
    }
}
