//! `hylla_enrichment_ready` — the store-backed dep-leveled batch feed.
//!
//! Builds a [`crate::plan::EnrichmentPlan`] from a scope's current nodes and
//! its dependency edges — structural containment (`from = parent, to = child`,
//! matching `docs/RUST_REWRITE_EVALUATION.md` "EDGES AT INGEST") PLUS `imports`
//! deps (`from = importer, to = target`), the R5 frontier widening — derives
//! the current
//! [`crate::ready::EnrichState`] from each node's stamped eligibility +
//! enrichment status, and returns the live ready frontier — recomputed per
//! call from state, never cached across writes (the same "cheaply
//! recomputed from enrichment_status counts" note the plan sketch makes).

use std::collections::HashSet;

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeCore, NodeId, NodeQuery, Scope, SnapshotPredicate};

use crate::handlers::context::{
    EnrichmentStore, HandlerError, is_containment_edge, is_import_edge,
};
use crate::plan::EnrichmentPlan;
use crate::policy::{Eligibility, EligibilityPolicy};
use crate::ready::{EnrichState, ReadyBatch};

/// Store-backed logic for `hylla_enrichment_ready`: streams every node plus
/// every containment and `imports` edge in `scope` AS OF `at` (cursor-drained —
/// SPEC §1.1.22 NO SILENT CAPS, so a large scope's ready-queue is never silently
/// partial), classifies each node's readiness state, and returns the
/// dep-leveled frontier gated on both edge kinds (R5).
///
/// The whole frontier is computed over the SAME pinned view (`at` bounds both
/// the node AND the edge stream), and working-band rows are skipped
/// (`version_start.is_working()`) exactly like [`super::context::read_node_at`]:
/// a bound spawn's ready-queue reflects the committed snapshot it is pinned to,
/// never a later ingest nor another session's in-flight working edit (SPEC
/// §14.1 authority).
///
/// Policy-ineligible nodes stay in the plan (they must keep counting SATISFIED
/// as dependencies, or a bookkeeping/stub child would deadlock its parent) but
/// are stripped from every EMITTED unit, and a unit left empty is dropped — so
/// a mixed SCC (ineligible + summarizable members in ONE cycle) offers only its
/// summarizable members, never a row nothing can ground a summary in (DL-124).
///
/// # Errors
/// Propagates the underlying [`EnrichmentStore`] error, or
/// [`crate::plan::PlanError`] if a containment or `imports` edge references a
/// node outside the streamed set (a corpus-graph construction bug).
pub async fn enrichment_ready<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    at: SnapshotPredicate,
) -> Result<ReadyBatch, HandlerError<S::Error>> {
    let mut node_stream = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    let mut cores: Vec<NodeCore> = Vec::new();
    let mut state = EnrichState::new();
    // Retained (never dropped from `cores`): an ineligible node must keep its
    // graph position so the plan's SCC/level derivation stays identical, but
    // must never be DISPATCHED. Dropping it here instead would rewrite the
    // dependency graph; the emission-side filter below is the exact fix.
    let mut ineligible_ids: HashSet<NodeId> = HashSet::new();
    while let Some(node) = node_stream.next().await {
        let node = node.map_err(HandlerError::Store)?;
        // Skip in-flight working rows: a bounded frontier is over committed
        // state only (a working edit straddling the pin must never surface).
        if node.version.version_start.is_working() {
            continue;
        }
        let ineligible = matches!(policy.classify(&node.core), Eligibility::Ineligible(_));
        let enriched = node.enrichment.is_some();
        if ineligible {
            ineligible_ids.insert(node.core.id.clone());
        }
        if ineligible || enriched {
            state.mark_satisfied(node.core.id.clone());
        }
        cores.push(node.core);
    }

    let mut edge_stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    let mut deps: Vec<(NodeId, NodeId)> = Vec::new();
    while let Some(edge) = edge_stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        // R5: the frontier gates on both structural containment AND `imports`
        // deps. An `imports` edge is `(importer, target)` = `(depender,
        // dependency)`, matching containment's `(parent, child)` orientation,
        // so both feed the plan's `(depender, dependency)` dep list directly.
        // An import target that resolves to a synthetic `code.ImportTarget`
        // stub is policy-ineligible ⇒ pre-satisfied above, so it never
        // deadlocks the frontier.
        if is_containment_edge(&edge) || is_import_edge(&edge) {
            deps.push((edge.from, edge.to));
        }
    }

    let plan = EnrichmentPlan::from_graph(&cores, &deps)?;
    let mut batch = plan.ready(&state);
    // An ineligible node counts SATISFIED as a dependency (never deadlocks a
    // dependent) yet is never a work item. A single-member unit is already
    // dropped by `ready()` (satisfied ⇒ `already_done`), but a MIXED SCC —
    // ineligible + summarizable members in one dependency cycle — is not: the
    // unit is emitted whole because one member is unsatisfied. Strip the
    // ineligible members from every emitted unit, then drop units left empty,
    // so no agent is ever handed a bookkeeping/stub/substrate row.
    if !ineligible_ids.is_empty() {
        for unit in &mut batch.units {
            unit.node_ids.retain(|id| !ineligible_ids.contains(id));
        }
        batch.units.retain(|unit| !unit.node_ids.is_empty());
    }
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus,
        Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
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
                veracity: None,
                embedding_rejected: false,
            },
            // Committed band: raw `Snapshot::new(1)` reads as WORKING, which the
            // snapshot-bounded ready stream now skips.
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
            enrichment: None,
        }
    }

    /// The single committed pin the fixtures land at (all bounded-ready tests
    /// here read AS OF band 1 unless they explicitly span bands).
    fn pin1() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).unwrap())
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
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
        }
    }

    fn import_edge(artifact: &ArtifactRef, from: &str, to: &str, version: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "hylla-ingest.imports@0.1.0".into(),
            confidence: 0.6,
            confidence_tier: ConfidenceTier::Inferred,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
        }
    }

    /// R5 acceptance: the frontier gates on `imports` deps too — a node with
    /// an unsummarized import dependency is NOT ready until that dependency is
    /// summarized (proves the widened `{contains, imports}` predicate, not
    /// containment-only).
    #[tokio::test]
    async fn ready_gates_on_imports_dep_until_target_summarized() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        // `importer` imports `target`; both are real summarizable decls (a
        // cross-file import resolving to a real node, not a stub).
        let importer = node(&artifact, "importer", "code.Function", 1);
        let target = node(&artifact, "target", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), target.clone()],
                edges: vec![import_edge(&artifact, "importer", "target", 1)],
            })
            .await
            .expect("apply fixture");

        // Nothing enriched: only `target` (no unsatisfied dep) is ready.
        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(ready_ids, StdHashSet::from([target.core.id.clone()]));

        // Summarize `target`; now `importer` becomes ready.
        let mut enriched_target = target.clone();
        enriched_target.enrichment = Some(Enrichment {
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
                nodes: vec![enriched_target],
                edges: Vec::new(),
            })
            .await
            .expect("apply enrichment");

        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(ready_ids, StdHashSet::from([importer.core.id.clone()]));
    }

    /// R5 no-deadlock guard: an `imports` dep resolving to a synthetic
    /// `code.ImportTarget` stub is policy-ineligible ⇒ counts satisfied, so
    /// the importer is ready IMMEDIATELY and the stub is never offered.
    #[tokio::test]
    async fn import_target_stub_dep_counts_satisfied_no_deadlock() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let importer = node(&artifact, "importer", "code.Function", 1);
        let stub = node(&artifact, "std::io", "code.ImportTarget", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), stub.clone()],
                edges: vec![import_edge(&artifact, "importer", "std::io", 1)],
            })
            .await
            .expect("apply fixture");

        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        // The stub is never a work item; the importer is immediately ready
        // since its only dep is the ineligible stub.
        assert_eq!(ready_ids, StdHashSet::from([importer.core.id.clone()]));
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
        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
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
        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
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

        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        let ready_ids: StdHashSet<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        // The anonymous block is never a work item; the parent is
        // immediately ready since its only child is policy-ineligible.
        assert_eq!(ready_ids, StdHashSet::from([parent.core.id.clone()]));
    }

    /// DL-124 mixed-SCC regression: a malformed containment CYCLE holding one
    /// `registry.SlotAnchor` bookkeeping row and one summarizable decl collapses
    /// into ONE unit, so the pre-satisfied-marking alone could not keep the
    /// anchor out of dispatch (the unit is emitted because its decl member is
    /// unsatisfied). Only the summarizable member may be offered; the anchor
    /// still counts satisfied as a dependency.
    #[tokio::test]
    async fn mixed_scc_offers_only_its_summarizable_member() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = DefaultEligibilityPolicy;

        let anchor = node(&artifact, "anchor", hylla_model::node::SLOT_ANCHOR_KIND, 1);
        let decl = node(&artifact, "decl", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![anchor.clone(), decl.clone()],
                // A cycle: the two nodes collapse into a single SCC unit.
                edges: vec![
                    contains_edge(&artifact, "anchor", "decl", 1),
                    contains_edge(&artifact, "decl", "anchor", 1),
                ],
            })
            .await
            .expect("apply fixture");

        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        let ready_ids: Vec<NodeId> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(
            ready_ids,
            vec![decl.core.id.clone()],
            "a bookkeeping anchor must never be dispatched, even inside a mixed SCC"
        );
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

        let batch = enrichment_ready(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        assert!(batch.units.is_empty());
    }
}
