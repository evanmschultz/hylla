//! Exact-generation obligations for accepted summaries whose content is retained.

use std::collections::{HashMap, HashSet};

use hylla_model::{Node, NodeId, Snapshot};
use hylla_storage::{RetainedSummaryInvalidation, Storage, StorageError};

pub(super) async fn prepare<S: Storage + ?Sized>(
    storage: &S,
    previous: &HashMap<NodeId, Node>,
    retained: &HashSet<NodeId>,
    stale: &HashSet<NodeId>,
    base: Snapshot,
) -> Result<Vec<RetainedSummaryInvalidation>, StorageError> {
    let mut ids: Vec<_> = retained.intersection(stale).collect();
    ids.sort();
    let mut obligations = Vec::new();
    for id in ids {
        let node = previous.get(id).ok_or_else(|| StorageError::CasDrift {
            id: id.clone(),
            cause: hylla_storage::CasDriftCause::TargetAbsent,
            detail: "retained summary target is absent from the pinned base".into(),
        })?;
        if !node.enrichment.as_ref().is_some_and(|summary| {
            summary.status == hylla_model::EnrichmentStatus::Enriched
                && !summary.summary.trim().is_empty()
        }) {
            continue;
        }
        let windows = storage.node_windows(&node.core.scope, id).await?;
        let matches: Vec<_> = windows
            .iter()
            .filter(|window| {
                window.start.snapshot == node.version.version_start
                    && window.start.snapshot <= base
                    && window.end.as_ref().is_none_or(|end| end.snapshot > base)
            })
            .collect();
        let [window] = matches.as_slice() else {
            return Err(StorageError::CasDrift {
                id: id.clone(),
                cause: hylla_storage::CasDriftCause::CorruptHistory,
                detail: "retained summary must resolve one exact generation at the ingest base"
                    .into(),
            });
        };
        obligations.push(RetainedSummaryInvalidation {
            node_id: id.clone(),
            expected_uuid: window.uuid.clone(),
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
        });
    }
    Ok(obligations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ChangeSet, Enrichment, EnrichmentStatus, Scope};
    use hylla_storage_sqlite::SqliteStorage;

    #[tokio::test]
    async fn retained_obligations_bind_exact_accepted_base_generation() {
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = hylla_test_support::fixtures::test_artifact();
        let first = Snapshot::committed(1).unwrap();
        let mut node =
            hylla_test_support::fixtures::make_node(&artifact, "retained", first.value());
        node.core.content = Some("unchanged bytes".into());
        node.enrichment = Some(Enrichment {
            summary: "accepted".into(),
            algo_provenance: "fixture".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
        });
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                nodes: vec![node.clone()],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .unwrap();
        let previous = [(node.core.id.clone(), node.clone())].into_iter().collect();
        let ids = [node.core.id.clone()].into_iter().collect();
        let missing_id = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("missing")
            .build();
        let missing = [missing_id.clone()].into_iter().collect();
        assert!(
            matches!(prepare(&storage, &previous, &missing, &missing, first).await,
            Err(StorageError::CasDrift { id, cause: hylla_storage::CasDriftCause::TargetAbsent, .. }) if id == missing_id),
            "missing retained identity fails loud before publication"
        );
        let obligations = prepare(&storage, &previous, &ids, &ids, first)
            .await
            .unwrap();
        assert_eq!(obligations.len(), 1);
        assert_eq!(obligations[0].expected_version_start, first);
        assert_eq!(
            obligations[0].expected_content_fingerprint,
            node.core.content_fingerprint()
        );
        let windows = storage
            .node_windows(&node.core.scope, &node.core.id)
            .await
            .unwrap();
        assert_eq!(obligations[0].expected_uuid, windows[0].uuid);
        assert!(
            prepare(&storage, &previous, &ids, &HashSet::new(), first)
                .await
                .unwrap()
                .is_empty()
        );
        let second = Snapshot::committed(2).unwrap();
        let mut successor = node.clone();
        successor.version = hylla_model::SnapshotWindow::open(second);
        successor.core.content = Some("changed bytes".into());
        storage
            .apply(ChangeSet {
                scope: node.core.scope.clone(),
                nodes: vec![successor],
                edges: Vec::new(),
                evict_file_paths: Vec::new(),
            })
            .await
            .unwrap();
        let replay = prepare(&storage, &previous, &ids, &ids, first)
            .await
            .unwrap();
        assert_eq!(
            replay, obligations,
            "later closure must not change a pinned-base obligation"
        );
        assert!(
            matches!(
                prepare(&storage, &previous, &ids, &ids, second).await,
                Err(StorageError::CasDrift {
                    cause: hylla_storage::CasDriftCause::CorruptHistory,
                    ..
                })
            ),
            "a generation closed at the base cannot be retained"
        );
        let mut no_summary = previous.clone();
        no_summary.get_mut(&node.core.id).unwrap().enrichment = None;
        assert!(
            prepare(&storage, &no_summary, &ids, &ids, first)
                .await
                .unwrap()
                .is_empty(),
            "never-accepted nodes have no replacement obligation"
        );
        let mut ineligible = previous.clone();
        ineligible
            .get_mut(&node.core.id)
            .unwrap()
            .enrichment
            .as_mut()
            .unwrap()
            .status = EnrichmentStatus::EnrichmentIneligible;
        assert!(
            prepare(&storage, &ineligible, &ids, &ids, first)
                .await
                .unwrap()
                .is_empty(),
            "ineligible enrichment is not accepted summary prose"
        );
    }
}
