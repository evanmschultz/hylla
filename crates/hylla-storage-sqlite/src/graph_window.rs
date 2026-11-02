//! A node window and its edge pages share one mutation-pinned SQLite snapshot.

use hylla_storage::{
    DisplayNode, GraphWindow, GraphWindowCounts, GraphWindowCursor, GraphWindowError,
    GraphWindowPosition, GraphWindowQuery, GraphWindowSize, ReadContext,
};
use rusqlite::{Connection, params};

use crate::reads::{parse_node_id, row_to_display_edge};
use crate::{SqliteError, SqliteStorage, scope_columns};

struct Token {
    namespace: String,
    selection: String,
    revision: i64,
    role: String,
    start: Option<String>,
    inclusive: bool,
    edge: Option<String>,
}

fn selection(query: &GraphWindowQuery) -> String {
    let (scope, artifact, branch) = scope_columns(&query.selection.scope);
    serde_json::to_string(&(
        scope,
        artifact,
        branch,
        &query.selection.include_kinds,
        &query.selection.exclude_kinds,
        query.window_size,
        query.edge_page_size.get(),
    ))
    .expect("graph selection")
}

fn decode(
    cursor: &GraphWindowCursor,
    role: &str,
    namespace: &str,
    revision: i64,
    selection: &str,
) -> Result<Token, GraphWindowError> {
    let (namespace_value, selection_value, revision_value, role_value, start, inclusive, edge): (
        String,
        String,
        i64,
        String,
        Option<String>,
        bool,
        Option<String>,
    ) = serde_json::from_str(&cursor.0).map_err(|_| GraphWindowError::InvalidCursor)?;
    let token = Token {
        namespace: namespace_value,
        selection: selection_value,
        revision: revision_value,
        role: role_value,
        start,
        inclusive,
        edge,
    };
    if token.role != role
        || matches!(role, "edge" | "crossing") != token.edge.is_some()
        || token.edge.as_ref().is_some_and(String::is_empty)
        || (token.start.is_none() && !token.inclusive)
        || (role == "next" && (token.start.is_none() || token.inclusive))
        || token
            .start
            .as_ref()
            .is_some_and(|id| parse_node_id(id).is_err())
    {
        return Err(GraphWindowError::InvalidCursor);
    }
    if token.namespace != namespace || token.selection != selection {
        return Err(GraphWindowError::ForeignCursor);
    }
    if token.revision != revision {
        return Err(GraphWindowError::StaleCursor);
    }
    Ok(token)
}

fn encode(
    namespace: &str,
    selection: &str,
    revision: i64,
    role: &str,
    start: Option<String>,
    inclusive: bool,
    edge: Option<String>,
) -> GraphWindowCursor {
    GraphWindowCursor(
        serde_json::to_string(&(namespace, selection, revision, role, start, inclusive, edge))
            .expect("graph cursor"),
    )
}

// Only selected window rows cross into Rust. SQLite handles corpus membership
// with indexed joins, not a corpus-sized identity list in the application.
const WINDOW_CTE: &str = "WITH s AS NOT MATERIALIZED (
    SELECT node_id, name, kind, enrichment_json IS NOT NULL AS enriched FROM nodes WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3
    AND version_end IS NULL),
    n AS NOT MATERIALIZED (SELECT * FROM s WHERE
        (json_array_length(?4)=0 OR kind IN (SELECT value FROM json_each(?4)))
        AND kind NOT IN (SELECT value FROM json_each(?5))),
    w AS (SELECT * FROM n WHERE ?6 IS NULL OR node_id > ?6 OR (?7 AND node_id=?6)
        ORDER BY node_id LIMIT ?8)";

impl SqliteStorage {
    /// All totals, payloads and continuation keys come from one read transaction.
    pub async fn graph_window(
        &self,
        query: GraphWindowQuery,
        context: ReadContext,
    ) -> Result<GraphWindow, GraphWindowError> {
        context.check()?;
        self.conn
            .with_read_context(context, move |conn| {
                // Storage failures must reach the retry boundary before COMMIT.
                match read(conn, &query) {
                    Ok(window) => Ok(Ok(window)),
                    Err(ReadError::Storage(error)) => Err(error),
                    Err(ReadError::Protocol(error)) => Ok(Err(error)),
                }
            })
            .await
            .map_err(|error| GraphWindowError::Storage(error.into()))?
    }
}

enum ReadError {
    Storage(SqliteError),
    Protocol(GraphWindowError),
}

impl From<GraphWindowError> for ReadError {
    fn from(error: GraphWindowError) -> Self {
        Self::Protocol(error)
    }
}

fn read(conn: &Connection, query: &GraphWindowQuery) -> Result<GraphWindow, ReadError> {
    let sql = |error: rusqlite::Error| ReadError::Storage(SqliteError::from(error));
    let stored = ReadError::Storage;
    let (namespace, revision): (String, i64) = conn
        .query_row(
            "SELECT uuid, revision FROM graph_window_revision WHERE singleton=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(sql)?;
    let fingerprint = selection(query);
    let (start, inclusive) = match &query.position {
        GraphWindowPosition::First => (None, true),
        GraphWindowPosition::AtId(id) => (Some(id.to_string()), true),
        GraphWindowPosition::Next(cursor) | GraphWindowPosition::Window(cursor) => {
            let role = if matches!(&query.position, GraphWindowPosition::Next(_)) {
                "next"
            } else {
                "window"
            };
            let token = decode(cursor, role, &namespace, revision, &fingerprint)?;
            (token.start, token.inclusive)
        }
    };
    let edge_role = match query.edge_class {
        hylla_storage::GraphWindowEdgeClass::Drawn => "edge",
        hylla_storage::GraphWindowEdgeClass::Crossing => "crossing",
    };
    let edge_after = if let Some(cursor) = &query.edge_after {
        if !matches!(query.position, GraphWindowPosition::Window(_)) {
            return Err(GraphWindowError::InvalidCursor.into());
        }
        let token = decode(cursor, edge_role, &namespace, revision, &fingerprint)?;
        if token.start != start || token.inclusive != inclusive {
            return Err(GraphWindowError::ForeignCursor.into());
        }
        token.edge
    } else {
        None
    };
    let (scope, artifact, branch) = scope_columns(&query.selection.scope);
    let include = serde_json::to_string(&query.selection.include_kinds).expect("string kinds");
    let exclude = serde_json::to_string(&query.selection.exclude_kinds).expect("string kinds");
    let limit = match query.window_size {
        GraphWindowSize::WholeCorpus => -1,
        GraphWindowSize::Nodes(size) => i64::from(size.get()),
    };
    let bindings = params![
        scope, artifact, branch, include, exclude, start, inclusive, limit
    ];
    if let GraphWindowPosition::AtId(id) = &query.position {
        let found: bool = conn
            .query_row(
                &format!("{WINDOW_CTE} SELECT EXISTS(SELECT 1 FROM n WHERE node_id=?9)"),
                params![
                    scope,
                    artifact,
                    branch,
                    include,
                    exclude,
                    start,
                    inclusive,
                    limit,
                    id.as_str()
                ],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if !found {
            let in_scope: bool = conn
                .query_row(
                    &format!("{WINDOW_CTE} SELECT EXISTS(SELECT 1 FROM s WHERE node_id=?9)"),
                    params![
                        scope,
                        artifact,
                        branch,
                        include,
                        exclude,
                        start,
                        inclusive,
                        limit,
                        id.as_str()
                    ],
                    |row| row.get(0),
                )
                .map_err(sql)?;
            if in_scope {
                return Err(GraphWindowError::PositionExcluded(id.clone()).into());
            }
            let elsewhere: bool = conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM nodes WHERE node_id=?1 AND version_end IS NULL)",
                    [id.as_str()],
                    |row| row.get(0),
                )
                .map_err(sql)?;
            return Err(if elsewhere {
                GraphWindowError::PositionOutsideScope(id.clone())
            } else {
                GraphWindowError::PositionNotFound(id.clone())
            }
            .into());
        }
    }
    let mut counts = GraphWindowCounts::default();
    let mut statement = conn
        .prepare(&format!(
            "{WINDOW_CTE} SELECT kind, COUNT(*),
        SUM((json_array_length(?4)=0 OR kind IN (SELECT value FROM json_each(?4)))
        AND kind NOT IN (SELECT value FROM json_each(?5))) FROM s GROUP BY kind"
        ))
        .map_err(sql)?;
    let mut rows = statement.query(bindings).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let kind: String = row.get(0).map_err(sql)?;
        let raw = u64::try_from(row.get::<_, i64>(1).map_err(sql)?)
            .map_err(|_| stored(SqliteError::CorruptRow("negative raw node count".into())))?;
        let included = u64::try_from(row.get::<_, i64>(2).map_err(sql)?).map_err(|_| {
            stored(SqliteError::CorruptRow(
                "negative included node count".into(),
            ))
        })?;
        counts.raw_nodes = counts
            .raw_nodes
            .checked_add(raw)
            .ok_or_else(|| stored(SqliteError::CorruptRow("graph count overflow".into())))?;
        counts.included_nodes = counts
            .included_nodes
            .checked_add(included)
            .ok_or_else(|| stored(SqliteError::CorruptRow("graph count overflow".into())))?;
        if included != raw {
            counts.excluded_by_kind.insert(kind, raw - included);
        }
    }
    drop(rows);
    drop(statement);
    let mut statement = conn
        .prepare(&format!(
            "{WINDOW_CTE} SELECT node_id, CAST(name AS BLOB), CAST(kind AS BLOB),
        enriched, EXISTS(SELECT 1 FROM edges child WHERE
        child.scope_kind=?1 AND child.artifact_id=?2 AND child.branch=?3
        AND child.from_id=w.node_id AND child.edge_family='contains' AND child.version_end IS NULL)
        FROM w ORDER BY node_id"
        ))
        .map_err(sql)?;
    let mut rows = statement.query(bindings).map_err(sql)?;
    let mut nodes = Vec::new();
    while let Some(row) = rows.next().map_err(sql)? {
        let required_text = |column, label| {
            crate::text::blob_text(row, column, label).and_then(|value| {
                value.ok_or_else(|| SqliteError::CorruptRow(format!("NULL {label}")))
            })
        };
        nodes.push(DisplayNode {
            id: parse_node_id(&row.get::<_, String>(0).map_err(sql)?).map_err(stored)?,
            name: required_text(1, "name").map_err(stored)?,
            kind: required_text(2, "kind").map_err(stored)?,
            enriched: row.get(3).map_err(sql)?,
            has_children: row.get(4).map_err(sql)?,
        });
    }
    drop(rows);
    drop(statement);
    let next = if limit > 0 {
        if let Some(last) = nodes.last() {
            let more: bool = conn
                .query_row(
                    &format!(
                        "{WINDOW_CTE} SELECT EXISTS(SELECT 1 FROM n WHERE node_id>?9 LIMIT 1)"
                    ),
                    params![
                        scope,
                        artifact,
                        branch,
                        include,
                        exclude,
                        start,
                        inclusive,
                        limit,
                        last.id.as_str()
                    ],
                    |row| row.get(0),
                )
                .map_err(sql)?;
            more.then(|| {
                encode(
                    &namespace,
                    &fingerprint,
                    revision,
                    "next",
                    Some(last.id.to_string()),
                    false,
                    None,
                )
            })
        } else {
            None
        }
    } else {
        None
    };
    let classified = format!("{WINDOW_CTE}, e AS (SELECT edges.uuid AS edge_key, edges.* FROM edges
        WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND version_end IS NULL),
        classified AS (SELECT e.*, CASE
        WHEN NOT EXISTS(SELECT 1 FROM s WHERE node_id=e.from_id) OR NOT EXISTS(SELECT 1 FROM s WHERE node_id=e.to_id) THEN 'unresolved'
        WHEN NOT EXISTS(SELECT 1 FROM n WHERE node_id=e.from_id) OR NOT EXISTS(SELECT 1 FROM n WHERE node_id=e.to_id) THEN 'filtered'
        WHEN EXISTS(SELECT 1 FROM w WHERE node_id=e.from_id) AND EXISTS(SELECT 1 FROM w WHERE node_id=e.to_id) THEN 'drawn'
        WHEN EXISTS(SELECT 1 FROM w WHERE node_id=e.from_id) OR EXISTS(SELECT 1 FROM w WHERE node_id=e.to_id) THEN 'crossing'
        ELSE 'outside' END AS class FROM e)");
    let mut statement = conn
        .prepare(&format!(
            "{classified} SELECT class, COUNT(*) FROM classified GROUP BY class"
        ))
        .map_err(sql)?;
    let mut rows = statement.query(bindings).map_err(sql)?;
    while let Some(row) = rows.next().map_err(sql)? {
        let class: String = row.get(0).map_err(sql)?;
        let count = u64::try_from(row.get::<_, i64>(1).map_err(sql)?)
            .map_err(|_| stored(SqliteError::CorruptRow("negative graph edge count".into())))?;
        match class.as_str() {
            "drawn" => counts.drawn_edges = count,
            "filtered" => counts.filtered_edges = count,
            "unresolved" => counts.unresolved_edges = count,
            "crossing" => counts.crossing_edges = count,
            "outside" => {}
            _ => {
                return Err(stored(SqliteError::CorruptRow(
                    "unknown graph edge class".into(),
                )));
            }
        }
    }
    drop(rows);
    drop(statement);
    let edge_class = match query.edge_class {
        hylla_storage::GraphWindowEdgeClass::Drawn => "drawn",
        hylla_storage::GraphWindowEdgeClass::Crossing => "crossing",
    };
    let mut statement = conn
        .prepare(&format!(
            "{classified} SELECT from_id, to_id, edge_family, relation_kind, edge_key
        FROM classified WHERE class='{edge_class}' AND (?9 IS NULL OR edge_key>?9)
        ORDER BY edge_key LIMIT ?10"
        ))
        .map_err(sql)?;
    let mut rows = statement
        .query(params![
            scope,
            artifact,
            branch,
            include,
            exclude,
            start,
            inclusive,
            limit,
            edge_after,
            i64::from(query.edge_page_size.get()) + 1
        ])
        .map_err(sql)?;
    let mut edges = Vec::new();
    let mut last_edge = None;
    let mut more_edges = false;
    while let Some(row) = rows.next().map_err(sql)? {
        if edges.len() == query.edge_page_size.get() as usize {
            more_edges = true;
            break;
        }
        edges.push(row_to_display_edge(row).map_err(stored)?);
        last_edge = Some(row.get::<_, String>(4).map_err(sql)?);
    }
    let edge_next = more_edges.then(|| {
        encode(
            &namespace,
            &fingerprint,
            revision,
            edge_role,
            start.clone(),
            inclusive,
            last_edge,
        )
    });
    let window = encode(
        &namespace,
        &fingerprint,
        revision,
        "window",
        start,
        inclusive,
        None,
    );
    // Keep global concept metadata and live membership on the cursor's revision.
    // The source join filters retired members without a corpus-sized Rust id set.
    let mut statement = conn
        .prepare(
            "SELECT c.node_id, CAST(c.name AS BLOB), CAST(c.content AS BLOB), e.from_id
        FROM nodes c LEFT JOIN edges e ON e.to_id=c.node_id
            AND e.relation_kind='expresses' AND e.version_end IS NULL
            AND EXISTS(SELECT 1 FROM nodes member WHERE member.node_id=e.from_id
                AND member.scope_kind=e.scope_kind AND member.artifact_id=e.artifact_id
                AND member.branch=e.branch AND member.version_end IS NULL)
        WHERE c.scope_kind='corpus' AND c.kind='concept.Concept' AND c.version_end IS NULL
        ORDER BY c.node_id, e.from_id",
        )
        .map_err(sql)?;
    let mut rows = statement.query([]).map_err(sql)?;
    let mut concept_groups: Vec<hylla_storage::GraphWindowConceptGroup> = Vec::new();
    while let Some(row) = rows.next().map_err(sql)? {
        let id = parse_node_id(&row.get::<_, String>(0).map_err(sql)?).map_err(stored)?;
        if concept_groups
            .last()
            .is_none_or(|group| group.concept_id != id)
        {
            let slug = crate::text::blob_text(row, 1, "concept name")
                .map_err(stored)?
                .ok_or_else(|| stored(SqliteError::CorruptRow("NULL concept name".into())))?;
            let summary = crate::text::blob_text(row, 2, "concept summary")
                .map_err(stored)?
                .filter(|summary| !summary.trim().is_empty())
                .ok_or_else(|| {
                    stored(SqliteError::CorruptRow(format!(
                        "concept {id} has no grounded summary"
                    )))
                })?;
            concept_groups.push(hylla_storage::GraphWindowConceptGroup {
                concept_id: id,
                slug,
                summary,
                members: Vec::new(),
            });
        }
        if let Some(member) = row.get::<_, Option<String>>(3).map_err(sql)? {
            concept_groups
                .last_mut()
                .expect("concept group")
                .members
                .push(parse_node_id(&member).map_err(stored)?);
        }
    }
    Ok(GraphWindow {
        concept_groups,
        nodes,
        edges,
        counts,
        window,
        next,
        edge_next,
    })
}
