//! Borrow the drawing columns while both tables are pinned by one read.

use std::sync::Arc;

use hylla_model::{
    ArtifactRef, ChangeSetError, EdgeFamily, NodeError, NodeIdBuilder, Scope, Snapshot,
    SnapshotPredicate,
};
use hylla_storage::GraphVisitor;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{Connection, Row, params_from_iter};

use crate::window::{
    EDGE_IDENTITY, Layout, NODE_IDENTITY, SnapshotIdentity, push_snapshot_predicate,
    without_start_seek,
};
use crate::{SqliteError, SqliteStorage, scope_columns};

impl SqliteStorage {
    pub(crate) async fn visit_graph(
        &self,
        artifact: &ArtifactRef,
        at: Snapshot,
        visitor: Arc<dyn GraphVisitor>,
    ) -> Result<(), SqliteError> {
        self.refuse_on_lean("visit_graph")?;
        artifact.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let root = NodeIdBuilder::new(artifact).build();
        let scope = Scope::Artifact(artifact.clone());
        let layout = self.layout();
        self.conn
            .with_read(move |conn| {
                visitor.begin();
                let graph = GraphRead {
                    conn,
                    layout,
                    scope: &scope,
                    at,
                    root: root.as_str(),
                };
                graph.visit(
                    NODE_IDENTITY,
                    "node_id, CAST(kind AS BLOB), CAST(name AS BLOB), enrichment_json IS NOT NULL",
                    |row| {
                        visitor.node(
                            graph.id(row, 0)?,
                            label(row, 1, "kind")?,
                            label(row, 2, "name")?,
                            row.get(3)?,
                        );
                        Ok(())
                    },
                )?;
                graph.visit(
                    EDGE_IDENTITY,
                    "from_id, to_id, edge_family, relation_kind",
                    |row| {
                        let token = text(row, 2)?;
                        let family = EdgeFamily::from_token(token).ok_or_else(|| {
                            SqliteError::CorruptRow(format!(
                                "unknown stored edge_family: {token:?}"
                            ))
                        })?;
                        let verb = text(row, 3)?;
                        let relation = (!verb.is_empty()).then_some(verb);
                        family.validate_relation_kind(relation).map_err(|e| {
                            SqliteError::CorruptRow(format!("invalid stored edge: {e}"))
                        })?;
                        visitor.edge(graph.id(row, 0)?, graph.id(row, 1)?, family, relation);
                        Ok(())
                    },
                )
            })
            .await
    }
}

struct GraphRead<'a> {
    conn: &'a Connection,
    layout: Layout,
    scope: &'a Scope,
    at: Snapshot,
    root: &'a str,
}

impl GraphRead<'_> {
    fn visit(
        &self,
        identity: SnapshotIdentity,
        columns: &str,
        visit: impl Fn(&Row<'_>) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        let (kind, artifact, branch) = scope_columns(self.scope);
        let mut params = vec![
            Value::Text(kind.into()),
            Value::Text(artifact.into()),
            Value::Text(branch.into()),
        ];
        let mut clauses = vec!["scope_kind = ? AND artifact_id = ? AND branch = ?".into()];
        push_snapshot_predicate(
            self.layout,
            &mut clauses,
            &mut params,
            Some(SnapshotPredicate::At(self.at)),
            identity,
        );
        // Seek the scope in identity order, not a time range followed by a sort.
        let predicates = clauses
            .into_iter()
            .map(without_start_seek)
            .collect::<Vec<_>>();
        let sql = format!(
            "SELECT {columns} FROM {} WHERE {} ORDER BY {}",
            identity.table,
            predicates.join(" AND "),
            identity.identity_cols.join(", "),
        );
        let mut statement = self.conn.prepare(&sql)?;
        let mut rows = statement.query(params_from_iter(params.iter()))?;
        while let Some(row) = rows.next()? {
            visit(row)?;
        }
        Ok(())
    }

    fn id<'a>(&self, row: &'a Row<'_>, index: usize) -> Result<&'a str, SqliteError> {
        let raw = text(row, index)?;
        // A validated root plus any slash-delimited suffix is a builder id.
        // Other roots (including cross-artifact ends) need the full parser.
        if !raw
            .strip_prefix(self.root)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        {
            crate::reads::parse_node_id(raw)?;
        }
        Ok(raw)
    }
}

fn text<'a>(row: &'a Row<'_>, index: usize) -> Result<&'a str, SqliteError> {
    row.get_ref(index)?
        .as_str()
        .map_err(|e| SqliteError::CorruptRow(format!("invalid graph text in column {index}: {e}")))
}

fn label<'a>(row: &'a Row<'_>, index: usize, column: &str) -> Result<&'a str, SqliteError> {
    let ValueRef::Blob(bytes) = row.get_ref(index)? else {
        return Err(SqliteError::CorruptRow(format!("node {column} is NULL")));
    };
    std::str::from_utf8(bytes)
        .map_err(|e| SqliteError::CorruptRow(format!("{column} is not valid UTF-8: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ConfidenceTier, Edge, SnapshotWindow};
    use hylla_storage::Storage;
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use std::sync::Mutex;

    type Point = (String, String, String, bool);
    type Link = (String, String, EdgeFamily, Option<String>);

    #[derive(Default)]
    struct Labels {
        nodes: Mutex<Vec<Point>>,
        links: Mutex<Vec<Link>>,
    }

    impl GraphVisitor for Labels {
        fn begin(&self) {
            self.nodes.lock().unwrap().clear();
            self.links.lock().unwrap().clear();
        }
        fn node(&self, id: &str, kind: &str, name: &str, enriched: bool) {
            self.nodes
                .lock()
                .unwrap()
                .push((id.into(), kind.into(), name.into(), enriched));
        }
        fn edge(&self, from: &str, to: &str, family: EdgeFamily, relation: Option<&str>) {
            self.links.lock().unwrap().push((
                from.into(),
                to.into(),
                family,
                relation.map(str::to_owned),
            ));
        }
    }

    #[tokio::test]
    async fn visit_graph_preserves_local_ids_labels_and_optional_verbs() {
        let db = SqliteStorage::open_in_memory().await.unwrap();
        Storage::ensure_schema(&db).await.unwrap();
        // The local root is known even when the branch starts with a slash.
        let artifact = ArtifactRef::new("repo", "/main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).unwrap();
        let a = make_node(&artifact, "a", at.0);
        let b = make_node(&artifact, "b", at.0);
        let mut changes = make_changeset(scope.clone(), vec![a.clone(), b.clone()]);
        for (edge_family, relation_kind) in [
            (EdgeFamily::Contains, None),
            (EdgeFamily::DependsOn, Some("imports".into())),
        ] {
            changes.edges.push(Edge {
                from: a.core.id.clone(),
                to: b.core.id.clone(),
                edge_family,
                relation_kind,
                scope: scope.clone(),
                algo_provenance: "human-curated".into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(at),
            });
        }
        Storage::apply(&db, changes).await.unwrap();
        let labels = Arc::new(Labels::default());
        Storage::visit_graph(&db, &artifact, at, labels.clone())
            .await
            .unwrap();
        let a = "repo@/main/a";
        let b = "repo@/main/b";
        assert_eq!(
            *labels.nodes.lock().unwrap(),
            [
                (a.into(), "code.Function".into(), "a".into(), false),
                (b.into(), "code.Function".into(), "b".into(), false),
            ]
        );
        assert_eq!(
            *labels.links.lock().unwrap(),
            [
                (a.into(), b.into(), EdgeFamily::Contains, None),
                (
                    a.into(),
                    b.into(),
                    EdgeFamily::DependsOn,
                    Some("imports".into())
                ),
            ]
        );
    }
}
