//! Which comments are board-change lines, on a Compact board file: the index that holds
//! those lines alone, and the read that asks it about given ids. A search by meaning
//! never embeds or scores a line, and this read lets it leave the lines out without
//! reading any comment's row. A Legacy file keeps no such index, so there the read
//! answers `None` and the caller reads the rows.

use hylla_model::{NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate};
use rusqlite::Connection;
use rusqlite::types::Value;

use super::{STREAM_CHUNK_ROWS, node_predicates, parse_node_id, where_clause};
use crate::{SqliteError, SqliteStorage};

/// What makes a row a board-change line: a comment whose payload holds a `change` that
/// is not JSON null, as the board's decoder reads it. Every other kind is settled by its
/// kind alone, so a write of one parses no JSON here. A row of bad JSON is no line: its
/// decoder refuses it wherever its row is read.
///
/// `idx_work_change_lines` holds this both as its condition, so it holds the lines
/// alone, and as a key, so a read that repeats this text exactly is answered from the
/// index and never reads a row's content.
const WORK_COMMENT_IS_CHANGE: &str = "(CASE WHEN kind <> 'work.comment' THEN 0 WHEN json_valid(content) THEN COALESCE(json_type(content, '$.change'), 'null') <> 'null' ELSE 0 END)";

/// The statement that makes `idx_work_change_lines`, a second time a no-op.
fn index_sql() -> String {
    format!(
        "CREATE INDEX IF NOT EXISTS idx_work_change_lines ON nodes
         (scope_kind, artifact_id, branch, node_id, {WORK_COMMENT_IS_CHANGE}, version_start, version_end)
         WHERE {WORK_COMMENT_IS_CHANGE};"
    )
}

/// Gives a Compact file the index of its board-change lines. A Compact file made before
/// the index existed gains it at its next open, built from the rows it holds. A Legacy
/// file is never given it.
///
/// # Errors
/// Storage failure.
pub(crate) fn ensure_index(conn: &Connection) -> Result<(), SqliteError> {
    conn.execute_batch(&index_sql())?;
    Ok(())
}

impl SqliteStorage {
    /// Which of `ids` are board-change lines at `at`, each once, sorted by id. On a
    /// Compact file the read is answered from `idx_work_change_lines`, which holds the
    /// lines alone and says what makes one, so it costs a seek per id and reads no
    /// row's content. Before this handle's work schema step it is the same answer,
    /// from the rows.
    ///
    /// `None`, with nothing read, on any file not known to be Compact: a Legacy file
    /// keeps no index of its lines, so the caller reads the rows.
    ///
    /// # Errors
    /// A stored id that is not a node id; storage failure.
    pub async fn work_change_lines_among_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<NodeId>>, SqliteError> {
        if !self.is_compact() {
            return Ok(None);
        }
        if ids.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let (sql, params) =
            Self::work_change_lines_query(scope, at, self.work_board_read_indexes());
        let mut keys: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
        keys.sort_unstable();
        keys.dedup();
        // A window, never the whole list, as the thread read takes its ids.
        let width = usize::try_from(STREAM_CHUNK_ROWS.get()).unwrap_or(usize::MAX);
        let windows = keys
            .chunks(width)
            .map(|window| serde_json::to_string(window).map(Value::Text))
            .collect::<Result<Vec<Value>, _>>()?;
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut lines = Vec::new();
                for window in &windows {
                    let mut statement = conn.prepare(&sql)?;
                    let mut bound = params.clone();
                    bound.push(window.clone());
                    let mut rows = statement.query(rusqlite::params_from_iter(bound.iter()))?;
                    while let Some(row) = rows.next()? {
                        lines.push(parse_node_id(&row.get::<_, String>(0)?)?);
                    }
                    drop(rows);
                    steps.add(&statement);
                }
                // An id is one line at a pin, however its versions fall.
                lines.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                lines.dedup();
                Ok(Some(lines))
            })
            .await
    }

    /// The statement of [`work_change_lines_among_at`](Self::work_change_lines_among_at),
    /// its last parameter the window of ids. `indexed`: the Compact work schema step
    /// ran on this handle and made `idx_work_change_lines`, so it names the index.
    /// The line's condition is repeated literally, which lets the partial index
    /// serve it and makes the index cover the read.
    fn work_change_lines_query(scope: &Scope, at: Snapshot, indexed: bool) -> (String, Vec<Value>) {
        let (mut clauses, params) = node_predicates(&NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::At(at)),
            ..NodeQuery::default()
        });
        clauses.push(WORK_COMMENT_IS_CHANGE.to_owned());
        clauses.push("node_id IN (SELECT value FROM json_each(?))".to_owned());
        let table = if indexed {
            "nodes INDEXED BY idx_work_change_lines"
        } else {
            "nodes"
        };
        (
            format!("SELECT node_id FROM {table} {}", where_clause(&clauses)),
            params,
        )
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::ArtifactRef;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::reads::tests::{
        assert_no_whole_table_or_temp_object, assert_plan_holds, populated_facts_store, store,
    };

    /// A Compact work file in `dir`, after its full schema step.
    async fn compact_work_store(dir: &std::path::Path) -> SqliteStorage {
        let path = dir.join("work.db");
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
        storage
    }

    /// The scope columns of `artifact`'s rows, as an insert lists them.
    fn scoped(artifact: &ArtifactRef) -> String {
        format!(
            "'artifact','{}','{}'",
            artifact.artifact_id, artifact.branch
        )
    }

    /// Which comments are board-change lines is answered by a seek per id in their
    /// own index, which covers the read, so no row's content is read for it. The
    /// facts file gets the index by the statement a Compact file is given it by.
    #[tokio::test]
    async fn the_change_lines_read_seeks_its_covering_index() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let ids = format!(r#"["{artifact}/comment/one","{artifact}/comment/two"]"#);
        for analyzed in [false, true] {
            let storage = populated_facts_store(analyzed).await;
            storage
                .conn
                .execute_batch(&format!(
                    "{} {}",
                    index_sql(),
                    if analyzed { "ANALYZE;" } else { "" }
                ))
                .await
                .expect("the Compact index");
            let at = Snapshot::committed(2).expect("pin");
            let (sql, mut params) = SqliteStorage::work_change_lines_query(&scope, at, true);
            params.push(Value::Text(ids.clone()));
            let plan: Vec<String> = storage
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
            let what = format!("change lines analyzed={analyzed}");
            let on_the_board: Vec<String> = plan
                .iter()
                .filter(|step| !step.starts_with("SCAN json_each"))
                .cloned()
                .collect();
            assert_no_whole_table_or_temp_object(&on_the_board, &what);
            assert_plan_holds(
                &plan,
                &[
                    "SEARCH nodes",
                    "COVERING INDEX idx_work_change_lines",
                    "node_id=?",
                ],
                &what,
            );
        }
    }

    /// A comment is a board-change line when its payload holds a change that is not
    /// null, as the board's decoder reads it, and only in the version open at the pin,
    /// committed or working, in the scope asked. No other kind is one, and a row of bad
    /// JSON is none. A Legacy file keeps no index of its lines, so there the read
    /// answers `None` and its caller reads the rows.
    ///
    /// Once the index is gone, the statement that names none gives the same answer from
    /// the rows. Only its answer is held there, not its plan: without the index it reads
    /// each asked id's rows.
    #[tokio::test]
    async fn the_change_lines_read_names_the_lines_open_at_the_pin() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let root = artifact.to_string();
        let scoped = scoped(&artifact);
        let elsewhere = format!("'artifact','{}','elsewhere'", artifact.artifact_id);
        let dir = tempfile::tempdir().expect("dir");
        let storage = compact_work_store(dir.path()).await;
        storage
            .conn
            .execute_batch(&format!(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content) VALUES
                 ({scoped},'{root}/comment/line','work.comment','n',1000000,NULL,'{{\"body\":\"\",\"change\":{{\"action\":\"pinned\"}}}}'),
                 ({scoped},'{root}/comment/said','work.comment','n',1000000,NULL,'{{\"body\":\"words\"}}'),
                 ({elsewhere},'{root}/comment/said','work.comment','n',1000000,NULL,'{{\"change\":{{\"action\":\"pinned\"}}}}'),
                 ({scoped},'{root}/comment/null-change','work.comment','n',1000000,NULL,'{{\"body\":\"words\",\"change\":null}}'),
                 ({scoped},'{root}/comment/torn','work.comment','n',1000000,NULL,'{{'),
                 ({scoped},'{root}/card/changed','work.card','n',1000000,NULL,'{{\"change\":{{\"action\":\"pinned\"}}}}'),
                 ({scoped},'{root}/comment/was-line','work.comment','n',1000000,2000000,'{{\"change\":{{\"action\":\"pinned\"}}}}'),
                 ({scoped},'{root}/comment/was-line','work.comment','n',2000000,NULL,'{{\"body\":\"words\"}}'),
                 ({scoped},'{root}/comment/became-line','work.comment','n',1000000,2000000,'{{\"body\":\"words\"}}'),
                 ({scoped},'{root}/comment/became-line','work.comment','n',2000000,NULL,'{{\"change\":{{\"action\":\"unpinned\"}}}}'),
                 ({scoped},'{root}/comment/working','work.comment','n',2000001,NULL,'{{\"change\":{{\"action\":\"pinned\"}}}}');"
            ))
            .await
            .expect("owned fixture");
        let id = |name: &str| parse_node_id(&format!("{root}/{name}")).expect("id");
        let asked: Vec<NodeId> = [
            "comment/line",
            "comment/said",
            "comment/null-change",
            "comment/torn",
            "card/changed",
            "comment/was-line",
            "comment/became-line",
            "comment/working",
            "comment/absent",
            "comment/line",
        ]
        .into_iter()
        .map(id)
        .collect();
        let first = Snapshot::committed(1).expect("pin");
        let second = Snapshot::committed(2).expect("pin");
        let working = Snapshot::working(2, 1).expect("pin");
        let pins: [(Snapshot, &[&str]); 3] = [
            (first, &["comment/line", "comment/was-line"]),
            (second, &["comment/became-line", "comment/line"]),
            (
                working,
                &["comment/became-line", "comment/line", "comment/working"],
            ),
        ];
        for (at, names) in pins {
            let wanted: Vec<NodeId> = names.iter().map(|n| id(n)).collect();
            assert_eq!(
                storage
                    .work_change_lines_among_at(&scope, &asked, at)
                    .await
                    .expect("the lines"),
                Some(wanted),
                "{at:?}"
            );
        }
        let legacy = store().await;
        legacy
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        assert_eq!(
            legacy
                .work_change_lines_among_at(&scope, &asked, second)
                .await
                .expect("a Legacy file's answer"),
            None,
            "a Legacy file keeps no index of its lines"
        );
        storage
            .conn
            .execute_batch("DROP INDEX idx_work_change_lines;")
            .await
            .expect("an older file");
        let window = serde_json::to_string(&asked.iter().map(NodeId::as_str).collect::<Vec<_>>())
            .expect("window");
        for (at, names) in pins {
            let (sql, mut params) = SqliteStorage::work_change_lines_query(&scope, at, false);
            params.push(Value::Text(window.clone()));
            let mut found: Vec<String> = storage
                .conn
                .with_read(move |conn| {
                    let mut statement = conn.prepare(&sql)?;
                    let found = statement
                        .query_map(rusqlite::params_from_iter(params.iter()), |row| {
                            row.get::<_, String>(0)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(found)
                })
                .await
                .expect("the rows' answer");
            found.sort_unstable();
            found.dedup();
            let names: Vec<String> = names.iter().map(|n| format!("{root}/{n}")).collect();
            assert_eq!(found, names, "{at:?}");
        }
    }

    /// Writes `count` open comments named `{prefix}-00000` on, every other one a
    /// board-change line, each with a closed version before it.
    async fn seed_comments(storage: &SqliteStorage, prefix: &str, count: usize) {
        let artifact = test_artifact();
        let (root, scoped) = (artifact.to_string(), scoped(&artifact));
        let last = count - 1;
        storage
            .conn
            .execute_batch(&format!(
                "WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < {last}),
                 v(i, start, finish) AS (SELECT i, 1000000, 2000000 FROM n UNION ALL SELECT i, 2000000, NULL FROM n)
                 INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,content)
                 SELECT {scoped}, printf('{root}/comment/{prefix}-%05d', i), 'work.comment', 'n', start, finish,
                        CASE WHEN i % 2 = 0 THEN '{{\"change\":{{\"action\":\"pinned\"}}}}' ELSE '{{\"body\":\"words\"}}' END
                 FROM v;"
            ))
            .await
            .expect("owned fixture");
    }

    /// The read's cost goes with the ids asked, never with the board: on a board of a
    /// few dozen other comments and on one of thousands, the same 300 ids, in two
    /// windows, cost the same VM steps, and neither reads a payload row.
    #[tokio::test]
    async fn the_change_lines_read_costs_the_ids_asked_not_the_board() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(2).expect("pin");
        let dir = tempfile::tempdir().expect("dir");
        let storage = compact_work_store(dir.path()).await;
        seed_comments(&storage, "asked", 300).await;
        let asked: Vec<NodeId> = (0..300)
            .map(|i| format!("{artifact}/comment/asked-{i:05}"))
            .map(|id| parse_node_id(&id).expect("id"))
            .collect();
        let wanted: Vec<NodeId> = asked.iter().step_by(2).cloned().collect();
        let mut costs = Vec::new();
        for (prefix, others) in [("other", 50), ("more", 5_000)] {
            seed_comments(&storage, prefix, others).await;
            let (steps, rows) = (
                storage.reader_vm_step_count(),
                storage.reader_payload_row_count(),
            );
            let lines = storage
                .work_change_lines_among_at(&scope, &asked, at)
                .await
                .expect("the lines");
            assert_eq!(lines.as_ref(), Some(&wanted), "beside {others} {prefix}");
            costs.push((
                storage.reader_vm_step_count() - steps,
                storage.reader_payload_row_count() - rows,
            ));
        }
        assert!(costs[0].0 > 0, "the read's steps are counted: {costs:?}");
        assert_eq!(costs[0], costs[1], "(steps, payload rows) on each board");
        assert_eq!(costs[0].1, 0, "no payload row is read");
    }
}
