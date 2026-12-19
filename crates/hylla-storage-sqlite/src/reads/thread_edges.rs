//! Pinned endpoints for board meaning search. The optional projection keeps
//! change lines in the known thread without making them searchable pieces.

use std::collections::HashSet;

use hylla_model::{EdgeQuery, NodeId, Scope, Snapshot, SnapshotPredicate};
use rusqlite::types::Value;

use super::{STREAM_CHUNK_ROWS, edge_predicates, parse_node_id, where_clause};
use crate::window::{ALIASED_NODE_IDENTITY, Layout, push_snapshot_predicate};
use crate::{SqliteError, SqliteStorage};

type Ends = Vec<(NodeId, NodeId)>;

impl SqliteStorage {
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
        Ok(self.thread_ends(scope, ids, kind, at, false).await?.0)
    }

    /// The `on` edges into these cards, and the sources that were change lines
    /// at the same pin. SQLite inspects content but returns no comment payload.
    ///
    /// # Errors
    /// A missing source, invalid endpoint or storage failure.
    pub async fn work_thread_ends_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<(Ends, HashSet<NodeId>), SqliteError> {
        self.thread_ends(scope, ids, "on", at, true).await
    }

    async fn thread_ends(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        kind: &str,
        at: Snapshot,
        flags: bool,
    ) -> Result<(Ends, HashSet<NodeId>), SqliteError> {
        let layout = self.layout();
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let (projection, mut params) = if flags {
            change_flag(layout, at)
        } else {
            (String::new(), Vec::new())
        };
        let (mut clauses, edge_params) = edge_predicates(
            layout,
            &EdgeQuery {
                scope: Some(scope.clone()),
                kinds: vec![kind.into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..Default::default()
            },
        );
        params.extend(edge_params);
        // A window, never the whole list: SQLite holds the list in a temporary
        // B-tree, which spills to a file once it outgrows the temp cache.
        clauses.push("to_id IN (SELECT value FROM json_each(?))".to_owned());
        let sql = format!(
            "SELECT from_id, to_id{projection} FROM edges INDEXED BY idx_edges_into {}",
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
        let scope = scope.clone();
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut lines = HashSet::new();
                let mut ends = Vec::new();
                for window in &windows {
                    let mut statement = conn.prepare(&sql)?;
                    let mut bound = params.clone();
                    bound.push(window.clone());
                    let mut rows = statement.query(rusqlite::params_from_iter(bound.iter()))?;
                    while let Some(row) = rows.next()? {
                        let from = parse_node_id(&row.get::<_, String>(0)?)?;
                        let to = parse_node_id(&row.get::<_, String>(1)?)?;
                        if flags
                            && row.get::<_, Option<bool>>(2)?.ok_or_else(|| {
                                SqliteError::NodeNotFound {
                                    scope: scope.clone(),
                                    id: from.clone(),
                                }
                            })?
                        {
                            lines.insert(from.clone());
                        }
                        ends.push((to, from));
                    }
                    drop(rows);
                    steps.add(&statement);
                }
                Ok((ends, lines))
            })
            .await
    }
}

// Bind the node window before the outer edge predicates, in SELECT order.
// A missing version yields NULL, distinct from absent or JSON-null `change`.
fn change_flag(layout: Layout, at: Snapshot) -> (String, Vec<Value>) {
    let mut clauses = vec![
        "n.scope_kind = edges.scope_kind AND n.artifact_id = edges.artifact_id
        AND n.branch = edges.branch AND n.node_id = edges.from_id"
            .to_owned(),
    ];
    let mut params = Vec::new();
    push_snapshot_predicate(
        layout,
        &mut clauses,
        &mut params,
        Some(SnapshotPredicate::At(at)),
        ALIASED_NODE_IDENTITY,
    );
    let sql = format!(
        ", (SELECT CASE WHEN n.kind = 'work.comment' THEN
        COALESCE(json_type(n.content, '$.change'), 'null') <> 'null' ELSE 0 END
        FROM nodes AS n {})",
        where_clause(&clauses)
    );
    (sql, params)
}
