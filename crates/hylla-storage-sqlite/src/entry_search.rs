//! The thread entries whose text holds a set of words, across every card, best
//! match first, one slice at a time: what the `[[` picker offers when a
//! comment is linked from another card.
//!
//! The keyword index drives the read, so it costs the words' hits, never the
//! board's comments. Each hit's card is found in the same statement, by a seek
//! on its own `on` edge (an answer's through its `answers` edge first), and
//! only for the rows of the slice.

use hylla_model::{EdgeQuery, Scope, Snapshot, SnapshotPredicate};
use hylla_storage::WorkEntryHit;
use rusqlite::types::Value;

use crate::board_text::PinCheck;
use crate::search::{KeywordIndex, fts5_phrase, parse_node_id, push_snapshot_predicate};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// The node kinds that are entries in a card's thread.
const ENTRY_KINDS: &str = "'work.comment','work.question','work.answer','work.outcome'";

impl SqliteStorage {
    /// Backs [`hylla_storage::Storage::work_entry_hits`]: the entries of
    /// `scope` open at `at` whose indexed text holds every word of `whole`
    /// and a word that begins with `prefix`, best match first and, among
    /// equal matches, the newest row first: the `rows` hits that follow the
    /// first `offset`. An empty ask finds nothing and reads nothing.
    ///
    /// On a Legacy file the index holds each row's stored JSON, so a hit may
    /// hold a word only in a name or a key of it; the caller checks the
    /// entry's own text. A board-change line is left out in the statement, so
    /// a slice still holds `rows` hits while more follow.
    ///
    /// # Errors
    /// [`SqliteError::KeywordPinOutrun`] on a Compact file when a row the pin
    /// saw has closed since; [`SqliteError::CorruptRow`] for an id this
    /// adapter did not write; [`SqliteError::Backend`] on a query failure.
    pub async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offset: u64,
        rows: u32,
    ) -> Result<Vec<WorkEntryHit>, SqliteError> {
        let Some(expr) = match_expr(whole, prefix) else {
            return Ok(Vec::new());
        };
        let index = self.keyword_index();
        let pin_check = match index {
            KeywordIndex::Legacy => None,
            KeywordIndex::Compact => PinCheck::of(Some(scope), Some(SnapshotPredicate::At(at)))?,
        };
        let (sql, params) = entry_hits_sql(scope, &expr, at, offset, rows, index);
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                if let Some(check) = &pin_check {
                    check.run(conn, &steps)?;
                }
                let mut stmt = conn.prepare(&sql)?;
                let mut found = stmt.query(rusqlite::params_from_iter(params.iter()))?;
                let mut hits = Vec::new();
                while let Some(row) = found.next()? {
                    let id: String = row.get(0)?;
                    let card: Option<String> = row.get(1)?;
                    hits.push(WorkEntryHit {
                        id: parse_node_id(&id)?,
                        card: card.as_deref().map(parse_node_id).transpose()?,
                    });
                }
                drop(found);
                steps.add(&stmt);
                Ok(hits)
            })
            .await
    }
}

/// The FTS5 expression for the ask: every whole word, and the prefix as a
/// beginning, each quoted so no typed mark is read as syntax; side by side,
/// so a row must hold them all. `None` when nothing is asked.
fn match_expr(whole: &[String], prefix: Option<&str>) -> Option<String> {
    let mut parts: Vec<String> = whole
        .iter()
        .filter(|w| !w.is_empty())
        .map(|w| fts5_phrase(w))
        .collect();
    if let Some(prefix) = prefix.filter(|p| !p.is_empty()) {
        parts.push(format!("{} *", fts5_phrase(prefix)));
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// The column of each index that holds a row's text: the Legacy index's
/// `name` holds a row's key, and the Compact index's `key` only a card's.
fn text_column(index: KeywordIndex) -> &'static str {
    match index {
        KeywordIndex::Legacy => "content",
        KeywordIndex::Compact => "text",
    }
}

/// The edge clauses of a read at `at`, unqualified, so inside a subquery over
/// `edges` they name its own row. As in the card-place read, `version_start`
/// is kept from the planner, so the seek on `from_id` drives.
fn edge_clauses(scope: &Scope, at: Snapshot) -> (String, Vec<Value>) {
    let (clauses, params) = crate::reads::edge_predicates(&EdgeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::At(at)),
        ..EdgeQuery::default()
    });
    let clauses: Vec<String> = clauses
        .into_iter()
        .map(|clause| {
            if clause == "version_start <= ?" {
                "+version_start <= ?".to_owned()
            } else {
                clause
            }
        })
        .collect();
    (clauses.join(" AND "), params)
}

/// The slice's statement. The inner query ranks and cuts the slice, so the
/// card seeks of the outer one run for its rows alone; its `OFFSET` keeps
/// SQLite from flattening it into the outer query.
fn entry_hits_sql(
    scope: &Scope,
    expr: &str,
    at: Snapshot,
    offset: u64,
    rows: u32,
    index: KeywordIndex,
) -> (String, Vec<Value>) {
    let table = index.table();
    let (edges, edge_params) = edge_clauses(scope, at);
    let mut clauses = vec![
        format!("{table} MATCH ?"),
        format!("n.kind IN ({ENTRY_KINDS})"),
    ];
    if index == KeywordIndex::Legacy {
        // The Compact index never holds a board-change line; this one does.
        clauses.push(
            "CASE WHEN json_valid(n.content) THEN json_type(n.content, '$.change') IS NULL ELSE 0 END"
                .to_owned(),
        );
    }
    let mut node_params = vec![Value::Text(format!("{} : ({expr})", text_column(index)))];
    push_snapshot_predicate(
        &mut clauses,
        &mut node_params,
        Some(SnapshotPredicate::At(at)),
    );
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    for (column, value) in [
        ("scope_kind", scope_kind),
        ("artifact_id", artifact_id),
        ("branch", branch),
    ] {
        clauses.push(format!("n.{column} = ?"));
        node_params.push(Value::Text(value.to_owned()));
    }
    let on = |from: &str| {
        format!(
            "(SELECT to_id FROM edges WHERE relation_kind = 'on' AND {edges} AND from_id = {from} LIMIT 1)"
        )
    };
    let question = format!(
        "(SELECT to_id FROM edges WHERE relation_kind = 'answers' AND {edges} AND from_id = h.node_id LIMIT 1)"
    );
    let sql = format!(
        "SELECT h.node_id,
             CASE WHEN h.kind = 'work.answer' THEN {through} ELSE {direct} END
         FROM (SELECT n.node_id AS node_id, n.kind AS kind, -bm25({table}) AS relevance, n.rowid AS r
               FROM {table} CROSS JOIN nodes n ON n.rowid = {table}.rowid
               WHERE {}
               ORDER BY relevance DESC, n.rowid DESC
               LIMIT ? OFFSET ?) h
         ORDER BY h.relevance DESC, h.r DESC",
        clauses.join(" AND "),
        through = on(&question),
        direct = on("h.node_id"),
    );
    // In the order the marks appear: the answer's two seeks, the direct seek,
    // then the ranked slice.
    let mut params = Vec::new();
    params.extend(edge_params.iter().cloned());
    params.extend(edge_params.iter().cloned());
    params.extend(edge_params);
    params.extend(node_params);
    params.push(Value::Integer(i64::from(rows)));
    params.push(Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
    (sql, params)
}

#[cfg(test)]
mod tests {
    use hylla_model::ArtifactRef;
    use hylla_storage::BoardFormat;

    use super::*;
    use crate::{StoreRole, WriteContention};

    /// The slice's statement, planned on both formats: each card seek, the
    /// answer's two and the direct one, searches `edges` by an index and never
    /// scans it, so a slice costs its own rows' seeks, not the board's edges.
    #[tokio::test]
    async fn each_card_seek_searches_an_edges_index() {
        for format in [BoardFormat::Legacy, BoardFormat::Compact] {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("work.db");
            if format == BoardFormat::Compact {
                hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
            }
            let storage = SqliteStorage::open_local_as(&path, StoreRole::Work)
                .await
                .expect("open");
            storage
                .configure_write_contention(
                    WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"),
                )
                .await
                .expect("contention");
            storage.ensure_schema().await.expect("schema");
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            assert_eq!(storage.board_format(), Some(format));
            let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("artifact"));
            let expr = match_expr(&["plan".to_owned()], Some("re")).expect("an ask");
            let at = Snapshot::committed(1).expect("pin");
            let (sql, params) = entry_hits_sql(&scope, &expr, at, 0, 128, storage.keyword_index());
            let plan = storage
                .conn
                .with_read(move |conn| {
                    let mut plan = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let plan = plan
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(plan)
                })
                .await
                .expect("plan");
            eprintln!("ENTRY_HITS_PLAN {format:?} {plan:?}");
            let seeks = plan
                .iter()
                .filter(|detail| detail.starts_with("SEARCH edges USING INDEX"))
                .count();
            assert_eq!(seeks, 3, "{format:?}: three card seeks: {plan:?}");
            // Each seek's check that no later version replaced its row reads
            // `edges` as `succ`, by the same index.
            assert!(
                plan.iter()
                    .filter(|detail| detail.contains("edges"))
                    .all(|detail| detail.starts_with("SEARCH")),
                "{format:?}: {plan:?}"
            );
            let scans = ["SCAN edges", "SCAN succ"];
            assert!(
                !plan
                    .iter()
                    .any(|detail| scans.iter().any(|scan| detail.starts_with(scan))),
                "{format:?}: {plan:?}"
            );
        }
    }
}
