//! SQL aggregation shares the row reads' temporal and scope predicates.

use crate::{SqliteError, SqliteStorage};
use hylla_model::{EdgeFamily, EdgeQuery, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::{GraphStats, ReadContext};
use rusqlite::params_from_iter;
use std::sync::atomic::Ordering;

impl SqliteStorage {
    /// Exhaustive label counts in one read transaction, without graph payloads.
    pub async fn graph_stats_with_context(
        &self,
        scope: Option<Scope>,
        at: SnapshotPredicate,
        context: ReadContext,
    ) -> Result<GraphStats, SqliteError> {
        let (nodes, node_params) = crate::reads::node_predicates(&NodeQuery {
            scope: scope.clone(),
            snapshot: Some(at),
            ..Default::default()
        });
        let (edges, edge_params) = crate::reads::edge_predicates(&EdgeQuery {
            scope,
            snapshot: Some(at),
            ..Default::default()
        });
        let node_sql = format!(
            "SELECT CAST(kind AS BLOB), COUNT(*) FROM nodes WHERE {} GROUP BY kind",
            nodes.join(" AND ")
        );
        let edge_sql = format!(
            "SELECT CAST(edge_family AS BLOB), CAST(relation_kind AS BLOB), CAST(confidence_tier AS BLOB), COUNT(*) FROM edges WHERE {} GROUP BY edge_family, relation_kind, confidence_tier",
            edges.join(" AND ")
        );
        let statements = self.reader_stats_statements.clone();
        self.conn
            .with_read_context(context, move |conn| {
                let mut stats = GraphStats::default();
                statements.fetch_add(1, Ordering::Relaxed);
                let mut statement = conn.prepare(&node_sql)?;
                let mut rows = statement.query(params_from_iter(node_params.iter()))?;
                while let Some(row) = rows.next()? {
                    let kind = crate::text::blob_text(row, 0, "stats node kind")?
                        .ok_or_else(|| SqliteError::CorruptRow("stats node kind is NULL".into()))?;
                    let count = aggregate_count(row, 1)?;
                    stats.node_count += count;
                    stats.nodes_by_kind.insert(kind, count);
                }
                statements.fetch_add(1, Ordering::Relaxed);
                let mut statement = conn.prepare(&edge_sql)?;
                let mut rows = statement.query(params_from_iter(edge_params.iter()))?;
                while let Some(row) = rows.next()? {
                    let family =
                        crate::text::blob_text(row, 0, "stats edge family")?.ok_or_else(|| {
                            SqliteError::CorruptRow("stats edge family is NULL".into())
                        })?;
                    let family = EdgeFamily::from_token(&family).ok_or_else(|| {
                        SqliteError::CorruptRow(format!("unknown stats edge family: {family:?}"))
                    })?;
                    let relation = crate::text::blob_text(row, 1, "stats relation kind")?
                        .ok_or_else(|| {
                            SqliteError::CorruptRow("stats relation kind is NULL".into())
                        })?;
                    let relation = (!relation.is_empty()).then_some(relation);
                    family
                        .validate_relation_kind(relation.as_deref())
                        .map_err(|error| SqliteError::CorruptRow(error.to_string()))?;
                    let tier = crate::text::blob_text(row, 2, "stats confidence tier")?
                        .ok_or_else(|| {
                            SqliteError::CorruptRow("stats confidence tier is NULL".into())
                        })?;
                    crate::reads::confidence_tier_from_str(&tier)?;
                    let count = aggregate_count(row, 3)?;
                    stats.edge_count += count;
                    *stats
                        .edges_by_kind
                        .entry(relation.unwrap_or_else(|| family.as_str().into()))
                        .or_default() += count;
                    *stats.edges_by_confidence_tier.entry(tier).or_default() += count;
                }
                Ok(stats)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_storage::Storage;

    #[tokio::test]
    async fn stats_validate_only_queried_labels_without_payload_decode() {
        use hylla_model::{
            ArtifactRef, ChangeSet, ConfidenceTier, Edge, Node, NodeCore, NodeIdBuilder, Snapshot,
            SnapshotWindow,
        };
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store.ensure_schema().await.unwrap();
        let artifact = ArtifactRef::new("stats-corruption", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).unwrap();
        let nodes: Vec<Node> = ["a", "b"]
            .into_iter()
            .map(|name| Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact).segment(name).build(),
                    scope: scope.clone(),
                    kind: "code.Function".into(),
                    name: name.into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(at),
                enrichment: None,
            })
            .collect();
        let edge = Edge {
            from: nodes[0].core.id.clone(),
            to: nodes[1].core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "stats-test".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(at),
        };
        store
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: vec![edge],
            })
            .await
            .unwrap();
        store
            .conn
            .with_conn(|conn| {
                conn.execute("UPDATE nodes SET enrichment_json = '{'", [])?;
                Ok(())
            })
            .await
            .unwrap();
        let pin = SnapshotPredicate::At(at);
        let control = store
            .graph_stats_with_context(Some(scope.clone()), pin, ReadContext::default())
            .await
            .unwrap();
        assert_eq!(control.nodes_by_kind.get("code.Function"), Some(&2));
        assert_eq!(control.edges_by_kind.get("contains"), Some(&1));
        for sql in [
            "UPDATE edges SET confidence_tier = 'bogus'",
            "UPDATE edges SET confidence_tier = 'EXTRACTED', edge_family = 'bogus'",
            "UPDATE edges SET edge_family = 'depends_on', relation_kind = ''",
            "UPDATE edges SET edge_family = 'contains', relation_kind = 'calls'",
            "UPDATE edges SET edge_family = 'contains', relation_kind = '', confidence_tier = CAST(x'ff' AS TEXT)",
            "UPDATE edges SET confidence_tier = 'EXTRACTED'; UPDATE nodes SET kind = CAST(x'ff' AS TEXT)",
        ] {
            store
                .conn
                .with_conn(move |conn| {
                    conn.execute_batch(sql)?;
                    Ok(())
                })
                .await
                .unwrap();
            assert!(
                matches!(
                    store
                        .graph_stats_with_context(Some(scope.clone()), pin, ReadContext::default())
                        .await,
                    Err(SqliteError::CorruptRow(_))
                ),
                "invalid queried field: {sql}"
            );
        }
        assert_eq!(store.reader_payload_row_count(), 0);
        assert_eq!(store.reader_edge_stream_decode_count(), 0);
    }

    #[cfg(feature = "read-test-hook")]
    #[tokio::test]
    async fn stats_cancel_at_execution_entry_and_release_connection() {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store.ensure_schema().await.unwrap();
        let context = ReadContext::default();
        let cancel = context.clone();
        let entered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let observed = entered.clone();
        store.set_read_test_hook(Some(std::sync::Arc::new(move |started| {
            if started {
                observed.store(true, Ordering::SeqCst);
                cancel.cancel();
            }
        })));
        let at = SnapshotPredicate::At(hylla_model::Snapshot::new(i64::MAX));
        let port: &dyn Storage = &store;
        let result = port.graph_stats_with_context(None, at, context).await;
        store.set_read_test_hook(None);
        assert!(entered.load(Ordering::SeqCst));
        assert!(
            matches!(result, Err(hylla_storage::StorageError::Backend(ref source))
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(
            port.graph_stats_with_context(None, at, ReadContext::default())
                .await
                .unwrap(),
            GraphStats::default()
        );
    }

    #[tokio::test]
    async fn queued_stats_cancel_before_sql_and_connection_remains_usable() {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store.ensure_schema().await.unwrap();
        let (entered, ready) = tokio::sync::oneshot::channel();
        let entered = std::sync::Mutex::new(Some(entered));
        let (release, released) = std::sync::mpsc::channel();
        let released = std::sync::Mutex::new(released);
        let occupied = store.clone();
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
        let context = ReadContext::default();
        let at = SnapshotPredicate::At(hylla_model::Snapshot::new(i64::MAX));
        let port: &dyn Storage = &store;
        let pending = port.graph_stats_with_context(None, at, context.clone());
        tokio::pin!(pending);
        assert!(futures::poll!(&mut pending).is_pending());
        context.cancel();
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), pending).await;
        release.send(()).unwrap();
        holder.await.unwrap().unwrap();
        let error = result
            .expect("cancellation does not wait on writer")
            .unwrap_err();
        assert!(
            matches!(error, hylla_storage::StorageError::Backend(ref source)
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(store.reader_stats_statement_count(), 0);
        assert_eq!(
            port.graph_stats_with_context(None, at, ReadContext::default())
                .await
                .unwrap(),
            GraphStats::default()
        );
        assert_eq!(store.reader_stats_statement_count(), 2);
    }

    #[tokio::test]
    async fn cancelled_stats_submit_nothing_and_fresh_context_reuses_connection() {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store.ensure_schema().await.unwrap();
        let context = ReadContext::default();
        context.cancel();
        let port: &dyn Storage = &store;
        let at = SnapshotPredicate::At(hylla_model::Snapshot::new(i64::MAX));
        let error = port
            .graph_stats_with_context(None, at, context)
            .await
            .unwrap_err();
        assert!(
            matches!(error, hylla_storage::StorageError::Backend(ref source)
            if matches!(source.downcast_ref::<SqliteError>(), Some(SqliteError::ReadCancelled)))
        );
        assert_eq!(store.reader_stats_statement_count(), 0);
        assert_eq!(
            port.graph_stats_with_context(None, at, ReadContext::default())
                .await
                .unwrap(),
            GraphStats::default()
        );
        assert_eq!(store.reader_stats_statement_count(), 2);
        assert_eq!(store.reader_payload_row_count(), 0);
        assert_eq!(store.reader_edge_stream_decode_count(), 0);
    }
}

fn aggregate_count(row: &rusqlite::Row<'_>, index: usize) -> Result<u64, SqliteError> {
    u64::try_from(row.get::<_, i64>(index)?)
        .map_err(|_| SqliteError::CorruptRow("negative stats count".into()))
}
