//! `hylla_enrichment_ready` — the store-backed dep-leveled batch feed.
//!
//! Builds a [`crate::plan::EnrichmentPlan`] from a scope's current nodes and
//! containment edges (`from = parent, to = child`, matching
//! `docs/RUST_REWRITE_EVALUATION.md` "EDGES AT INGEST"), derives the current
//! [`crate::ready::EnrichState`] from each node's stamped eligibility +
//! enrichment status, and returns the live ready frontier — recomputed per
//! call from state, never cached across writes (the same "cheaply
//! recomputed from enrichment_status counts" note the plan sketch makes).

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeCore, NodeId, NodeQuery, Scope};

use crate::handlers::context::{EnrichmentStore, HandlerError, is_containment_edge};
use crate::plan::EnrichmentPlan;
use crate::policy::{Eligibility, EligibilityPolicy};
use crate::ready::{EnrichState, ReadyBatch};

/// Store-backed logic for `hylla_enrichment_ready`: streams every node and
/// containment edge in `scope` (cursor-drained — SPEC §1.1.22 NO SILENT
/// CAPS, so a large scope's ready-queue is never silently partial),
/// classifies each node's readiness state, and returns the dep-leveled
/// frontier.
///
/// # Errors
/// Propagates the underlying [`EnrichmentStore`] error, or
/// [`crate::plan::PlanError`] if the scope's containment edges reference a
/// node outside the streamed set (a corpus-graph construction bug).
pub async fn enrichment_ready<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
) -> Result<ReadyBatch, HandlerError<S::Error>> {
    let mut node_stream = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    let mut cores: Vec<NodeCore> = Vec::new();
    let mut state = EnrichState::new();
    while let Some(node) = node_stream.next().await {
        let node = node.map_err(HandlerError::Store)?;
        let ineligible = matches!(policy.classify(&node.core), Eligibility::Ineligible(_));
        let enriched = node.enrichment.is_some();
        if ineligible || enriched {
            state.mark_satisfied(node.core.id.clone());
        }
        cores.push(node.core);
    }

    let mut edge_stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    let mut deps: Vec<(NodeId, NodeId)> = Vec::new();
    while let Some(edge) = edge_stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        if is_containment_edge(&edge) {
            deps.push((edge.from, edge.to));
        }
    }

    let plan = EnrichmentPlan::from_graph(&cores, &deps)?;
    Ok(plan.ready(&state))
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus,
        Node, NodeCore, NodeIdBuilder, Version, VersionWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;
    use std::collections::HashSet as StdHashSet;

    use super::*;
    use crate::policy::DefaultEligibilityPolicy;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, version: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: VersionWindow::open(Version::new(version)),
            enrichment: None,
        }
    }

    fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(version)),
        }
    }

    /// The acceptance behavior this unit exists for: a ready batch respects
    /// dep-levels — a parent is not ready until its containment child is
    /// enriched, matching `EnrichmentPlan::ready`'s own pure-layer contract
    /// (`crate::plan`/`crate::ready` tests) now exercised end-to-end against
    /// a real store.
    #[tokio::test]
    async fn ready_batch_respects_containment_levels() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let child = node(&artifact, "child", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![contains_edge(&artifact, "parent", "child", 1)],
            })
            .await
            .expect("apply fixture");

        // Nothing enriched yet: only the child (no unsatisfied deps) is ready.
        let batch = enrichment_ready(&storage, &policy, &scope).await.unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(ready_ids, StdHashSet::from([child.core.id.clone()]));

        // Enrich the child directly through storage (bypassing the gated
        // submit path is fine here — this test exercises `ready`'s own
        // state-derivation, not the gate).
        let mut enriched_child = child.clone();
        enriched_child.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        });
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![enriched_child],
                edges: Vec::new(),
            })
            .await
            .expect("apply enrichment");

        // Now the parent becomes ready; the (now-satisfied) child drops out.
        let batch = enrichment_ready(&storage, &policy, &scope).await.unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(ready_ids, StdHashSet::from([parent.core.id.clone()]));
    }

    #[tokio::test]
    async fn ineligible_child_is_never_offered_and_unblocks_its_parent() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let parent = node(&artifact, "parent", "code.File", 1);
        let anon_block = node(&artifact, "block_0", "code.Block", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), anon_block.clone()],
                edges: vec![contains_edge(&artifact, "parent", "block_0", 1)],
            })
            .await
            .expect("apply fixture");

        let batch = enrichment_ready(&storage, &policy, &scope).await.unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        // The anonymous block is never a work item; the parent is
        // immediately ready since its only child is policy-ineligible.
        assert_eq!(ready_ids, StdHashSet::from([parent.core.id.clone()]));
    }

    #[tokio::test]
    async fn already_enriched_nodes_drop_out_of_the_frontier() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let mut leaf = node(&artifact, "leaf", "code.Function", 1);
        leaf.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        });
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![leaf],
                edges: Vec::new(),
            })
            .await
            .expect("apply fixture");

        let batch = enrichment_ready(&storage, &policy, &scope).await.unwrap();
        assert!(batch.units.is_empty());
    }
}
