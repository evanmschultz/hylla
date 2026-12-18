//! `hylla_enrichment_ready` — the store-backed dep-leveled batch feed.
//!
//! Builds a [`crate::plan::EnrichmentPlan`] from a scope's current nodes and
//! its dependency edges — structural containment (`from = parent, to = child`,
//! edges built at ingest) PLUS the
//! language-server dependency verbs (`from = user, to = used`) — derives
//! the current
//! [`crate::ready::EnrichState`] from each node's stamped eligibility +
//! enrichment status, and returns the live ready frontier — recomputed per
//! call from state, never cached across writes (the same "cheaply
//! recomputed from enrichment_status counts" note the plan sketch makes).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use futures::StreamExt;
use hylla_model::{
    EdgeQuery, EnrichmentStatus, NodeCore, NodeId, NodeQuery, Scope, SnapshotPredicate,
};

use crate::handlers::context::{
    EnrichmentStore, HandlerError, is_containment_edge, is_dependency_edge,
};
use crate::plan::EnrichmentPlan;
use crate::policy::{Eligibility, EligibilityPolicy};
use crate::ready::{EnrichState, ReadyBatch};

/// One authorization-ready candidate. `original_member_ids` preserves the
/// whole SCC as planned, while `dispatch` contains only unfinished work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizationReadyCandidate {
    /// Every member of the ready SCC before satisfied members are projected out
    /// for dispatch.
    pub original_member_ids: Vec<NodeId>,
    /// The unit actually safe to hand to the enrichment worker.
    pub dispatch: crate::ready::ReadyUnit,
}

/// The pinned ready frontier plus the exact node cores needed to authorize
/// visibility of its candidates at the MCP boundary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AuthorizationReadySnapshot {
    /// Ready candidates, excluding empty or quarantined units.
    pub candidates: Vec<AuthorizationReadyCandidate>,
    /// Every committed node core from the single pinned node stream used to
    /// derive this snapshot. Missing edge endpoints are never inserted.
    pub node_cores: BTreeMap<NodeId, NodeCore>,
    /// Every node the policy owes a summary at this pin, summarised or not.
    pub summarizable: BTreeSet<NodeId>,
    /// The members of [`Self::summarizable`] already carrying a summary.
    pub summarized: BTreeSet<NodeId>,
    /// Unfinished nodes enrichment can eventually dispatch at this pin. Includes
    /// carried summaries due for review, but not work blocked by quarantine.
    pub unsatisfied: BTreeSet<NodeId>,
}

/// Store-backed logic for `hylla_enrichment_ready`: streams every node plus
/// every containment and dependency edge in `scope` AS OF `at` (cursor-drained —
/// no silent caps, so a large scope's ready-queue is never silently
/// partial), classifies each node's readiness state, and returns the
/// dep-leveled frontier gated on both edge kinds.
///
/// The whole frontier is computed over the SAME pinned view (`at` bounds both
/// the node AND the edge stream), and working-band rows are skipped
/// (`snapshot_start.is_working()`) exactly like [`super::context::read_node_at`]:
/// a bound spawn's ready-queue reflects the committed snapshot it is pinned to,
/// never a later ingest nor another session's in-flight working edit.
///
/// Satisfied nodes — policy-ineligible, or already carrying a summary written
/// for their version —
/// stay in the plan (they must keep counting SATISFIED as dependencies, or a
/// bookkeeping/stub child would deadlock its parent) but are stripped from every
/// EMITTED unit, and a unit left empty is dropped. A cycle collapses into ONE
/// unit that stays unsatisfied while any member is unsummarized, so without the
/// strip a partially complete cycle re-offers its finished members and re-spends
/// their tokens; suppressing the whole unit instead would deadlock the cycle.
///
/// # Errors
/// Propagates the underlying [`EnrichmentStore`] error or a planning error for
/// a complete dependency graph. Dependency edges with an endpoint absent from
/// the pinned node stream instead quarantine their visible endpoint(s), so an
/// unrelated complete unit remains available without exposing the missing ID.
pub async fn enrichment_ready_snapshot<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    at: SnapshotPredicate,
) -> Result<AuthorizationReadySnapshot, HandlerError<S::Error>> {
    let mut node_stream = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    let mut cores: Vec<NodeCore> = Vec::new();
    let mut node_cores: BTreeMap<NodeId, NodeCore> = BTreeMap::new();
    let mut state = EnrichState::new();
    let mut never_summarized: HashSet<NodeId> = HashSet::new();
    let mut summarizable: BTreeSet<NodeId> = BTreeSet::new();
    let mut summarized: BTreeSet<NodeId> = BTreeSet::new();
    let mut unsatisfied = BTreeSet::new();
    while let Some(node) = node_stream.next().await {
        let node = node.map_err(HandlerError::Store)?;
        // Skip in-flight working rows: a bounded frontier is over committed
        // state only (a working edit straddling the pin must never surface).
        if node.version.snapshot_start.is_working() {
            continue;
        }
        let ineligible = matches!(policy.classify(&node.core)?, Eligibility::Ineligible(_));
        let enriched = node.enrichment.is_some();
        // A summary carried onto this version and marked `review_due` is a
        // placeholder the version takes one new summary for: the node is
        // offered, and what rests on it waits for that summary.
        let carried_due = node
            .enrichment
            .as_ref()
            .is_some_and(|e| e.status == EnrichmentStatus::Enriched && e.review_due);
        // Retained (never dropped from `cores`): a satisfied node must keep its
        // graph position so the plan's SCC/level derivation stays identical,
        // but must never be DISPATCHED. Dropping it here instead would rewrite
        // the dependency graph; the emission-side filter below is the fix.
        if ineligible || (enriched && !carried_due) {
            state.mark_satisfied(node.core.id.clone());
        } else {
            unsatisfied.insert(node.core.id.clone());
        }
        // An ineligible node never carries a summary, so nothing accumulates
        // across it and it adds no step to a dependant's level. An ENRICHED
        // node does carry one, so it keeps its step.
        if ineligible {
            never_summarized.insert(node.core.id.clone());
        } else {
            summarizable.insert(node.core.id.clone());
            if enriched {
                summarized.insert(node.core.id.clone());
            }
        }
        node_cores.insert(node.core.id.clone(), node.core.clone());
        cores.push(node.core);
    }

    let mut edge_stream = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(at),
        ..Default::default()
    });
    let mut deps: Vec<(NodeId, NodeId)> = Vec::new();
    let mut quarantined_ids: HashSet<NodeId> = HashSet::new();
    while let Some(edge) = edge_stream.next().await {
        let edge = edge.map_err(HandlerError::Store)?;
        // The frontier gates on structural containment AND the language-server
        // dependency verbs. Both orientations are already `(depender,
        // dependency)` — containment's `(parent, child)`, a verb edge's
        // `(user, used)` — so both feed the plan's dep list directly. A
        // policy-ineligible dependency is pre-satisfied above, so it never
        // deadlocks the frontier. Mutual recursion is a cycle the plan's SCC
        // condensation collapses into one co-dispatched unit, which is also
        // the one level its members share.
        if is_containment_edge(&edge) || is_dependency_edge(&edge) {
            let from_present = node_cores.contains_key(&edge.from);
            let to_present = node_cores.contains_key(&edge.to);
            if from_present && to_present {
                deps.push((edge.from, edge.to));
            } else {
                // The edge is incomplete at this pin. Do not give
                // `from_graph` a partial graph: quarantine each endpoint that
                // is visible, then let unrelated complete units proceed.
                if from_present {
                    quarantined_ids.insert(edge.from);
                }
                if to_present {
                    quarantined_ids.insert(edge.to);
                }
            }
        }
    }

    let plan = EnrichmentPlan::from_graph(&cores, &deps, &never_summarized)?;
    if !quarantined_ids.is_empty() {
        // A whole cycle is quarantined together. Its unfinished members also
        // block other units, but a member already satisfied is no obstacle.
        let mut dependants = BTreeMap::<&NodeId, Vec<usize>>::new();
        for (index, unit) in plan.units.iter().enumerate() {
            for dependency in &unit.dep_nodes {
                if unsatisfied.contains(dependency) {
                    dependants.entry(dependency).or_default().push(index);
                }
            }
        }
        let mut blocked: Vec<_> = quarantined_ids
            .iter()
            .map(|id| plan.node_unit[id])
            .collect();
        let mut seen = HashSet::new();
        while let Some(index) = blocked.pop() {
            if seen.insert(index) {
                for member in &plan.units[index].members {
                    if unsatisfied.remove(member)
                        && let Some(next) = dependants.get(member)
                    {
                        blocked.extend(next.iter().copied());
                    }
                }
            }
        }
    }
    let batch = plan.ready(&state);
    // A satisfied node — ineligible, or already summarized — counts as a
    // dependency (never deadlocks a dependent) yet is never a work item. A
    // single-member unit is already dropped by `ready()` (satisfied ⇒
    // `already_done`), but a PARTIALLY satisfied SCC is not: the unit is
    // emitted whole because one member is unsatisfied. Strip the satisfied
    // members from every emitted unit, then drop units left empty, so no agent
    // is handed a bookkeeping/stub/substrate row, and no restart re-spends
    // tokens on a cycle member whose summary is already durable.
    let candidates = batch
        .units
        .into_iter()
        .filter_map(|unit| {
            // A dangling edge taints the complete plan unit containing every
            // visible endpoint. Do not publish a partial SCC/unit.
            if unit.node_ids.iter().any(|id| quarantined_ids.contains(id)) {
                return None;
            }
            let original_member_ids = unit.node_ids.clone();
            let mut dispatch = unit;
            dispatch.node_ids.retain(|id| !state.is_satisfied(id));
            (!dispatch.node_ids.is_empty()).then_some(AuthorizationReadyCandidate {
                original_member_ids,
                dispatch,
            })
        })
        .collect();
    Ok(AuthorizationReadySnapshot {
        candidates,
        node_cores,
        summarizable,
        summarized,
        unsatisfied,
    })
}

/// Compatibility projection for existing callers that only need dispatchable
/// units. Authorization-aware callers should use [`enrichment_ready_snapshot`]
/// so original SCC membership and pinned node cores stay available together.
pub async fn enrichment_ready<S: EnrichmentStore>(
    store: &S,
    policy: &dyn EligibilityPolicy,
    scope: &Scope,
    at: SnapshotPredicate,
) -> Result<ReadyBatch, HandlerError<S::Error>> {
    let snapshot = enrichment_ready_snapshot(store, policy, scope, at).await?;
    Ok(ReadyBatch {
        units: snapshot
            .candidates
            .into_iter()
            .map(|candidate| candidate.dispatch)
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use futures::{StreamExt, stream};
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus,
        Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;
    use std::collections::HashSet as StdHashSet;
    use std::fmt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::policy::fixture_policy;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            // Committed band: raw `Snapshot::new(1)` reads as WORKING, which the
            // snapshot-bounded ready stream now skips.
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
            enrichment: None,
            position: None,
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
            span: None,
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
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(version).unwrap()),
        }
    }

    fn verb_edge(artifact: &ArtifactRef, from: &str, to: &str, verb: &str) -> Edge {
        Edge {
            relation_kind: Some(verb.into()),
            algo_provenance: "lsp.definition@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            ..import_edge(artifact, from, to, 1)
        }
    }

    fn enriched(mut node: Node) -> Node {
        node.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {}", node.core.name),
        });
        node
    }

    async fn offered(storage: &SqliteStorage, scope: &Scope) -> StdHashSet<NodeId> {
        enrichment_ready(storage, &fixture_policy(), scope, pin1())
            .await
            .expect("ready")
            .units
            .into_iter()
            .flat_map(|u| u.node_ids)
            .collect()
    }

    /// A type is offered only once the trait it implements carries a summary,
    /// and a barrel only once the name it re-exports does.
    #[tokio::test]
    async fn implements_and_re_exports_hold_the_dependant_back() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let shape = node(&artifact, "Shape", "code.Function", 1);
        let square = node(&artifact, "Square", "code.Function", 1);
        let exposed = node(&artifact, "area", "code.Function", 1);
        let barrel = node(&artifact, "index", "code.Function", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    shape.clone(),
                    square.clone(),
                    exposed.clone(),
                    barrel.clone(),
                ],
                edges: vec![
                    verb_edge(&artifact, "Square", "Shape", "implements"),
                    verb_edge(&artifact, "index", "area", "re-exports"),
                ],
            })
            .await
            .expect("apply fixture");
        assert_eq!(
            offered(&storage, &scope).await,
            StdHashSet::from([shape.core.id.clone(), exposed.core.id.clone()])
        );
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![enriched(shape), enriched(exposed)],
                edges: Vec::new(),
            })
            .await
            .expect("summarise the depended-on nodes");
        assert_eq!(
            offered(&storage, &scope).await,
            StdHashSet::from([square.core.id.clone(), barrel.core.id.clone()])
        );
    }

    /// Two barrels re-exporting each other, and a trait whose default method
    /// names its implementor, are cycles: each collapses into ONE unit offered
    /// whole, and once its members carry summaries the file above them is
    /// offered — the frontier drains instead of waiting forever.
    #[tokio::test]
    async fn re_export_and_implements_cycles_do_not_deadlock_the_frontier() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a", "code.Function", 1);
        let b = node(&artifact, "b", "code.Function", 1);
        let tr = node(&artifact, "Trait", "code.Function", 1);
        let ty = node(&artifact, "Type", "code.Function", 1);
        let file = node(&artifact, "file", "file.Source", 1);
        let all = [&a, &b, &tr, &ty];
        let mut edges = vec![
            verb_edge(&artifact, "a", "b", "re-exports"),
            verb_edge(&artifact, "b", "a", "re-exports"),
            verb_edge(&artifact, "Type", "Trait", "implements"),
            verb_edge(&artifact, "Trait", "Type", "references"),
        ];
        edges.extend(
            all.iter()
                .map(|n| contains_edge(&artifact, "file", n.core.name.as_str(), 1)),
        );
        let mut nodes: Vec<Node> = all.iter().map(|n| (*n).clone()).collect();
        nodes.push(file.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply fixture");

        let units: Vec<StdHashSet<NodeId>> =
            enrichment_ready(&storage, &fixture_policy(), &scope, pin1())
                .await
                .expect("ready")
                .units
                .into_iter()
                .map(|u| u.node_ids.into_iter().collect())
                .collect();
        let as_set = |nodes: &[&Node]| -> StdHashSet<NodeId> {
            nodes.iter().map(|n| n.core.id.clone()).collect()
        };
        assert_eq!(units.len(), 2, "one unit per cycle: {units:?}");
        assert!(units.contains(&as_set(&[&a, &b])), "{units:?}");
        assert!(units.contains(&as_set(&[&tr, &ty])), "{units:?}");

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: all.iter().map(|n| enriched((*n).clone())).collect(),
                edges: Vec::new(),
            })
            .await
            .expect("summarise both cycles");
        assert_eq!(
            offered(&storage, &scope).await,
            StdHashSet::from([file.core.id.clone()])
        );
    }

    /// A summary carried onto a new version and marked review due is a
    /// placeholder: the ready route offers its node for one new summary and
    /// holds back what rests on it until then. Once the new summary lands the
    /// node is no longer offered. A due record on a policy-ineligible node is
    /// never offered.
    #[tokio::test]
    async fn a_carried_due_summary_is_offered_once_and_holds_its_dependant_back() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let due = |node: Node| {
            let mut node = enriched(node);
            if let Some(enrichment) = node.enrichment.as_mut() {
                enrichment.review_due = true;
            }
            node
        };
        let callee = node(&artifact, "callee", "code.Function", 1);
        let caller = node(&artifact, "caller", "code.Function", 1);
        let stub = node(&artifact, "std::io", "code.ImportTarget", 1);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![due(callee.clone()), caller.clone(), due(stub)],
                edges: vec![verb_edge(&artifact, "caller", "callee", "calls")],
            })
            .await
            .expect("apply fixture");
        assert_eq!(
            offered(&storage, &scope).await,
            StdHashSet::from([callee.core.id.clone()]),
            "the due node is offered; its caller waits on it; the ineligible stub never"
        );
        let snapshot = enrichment_ready_snapshot(&storage, &fixture_policy(), &scope, pin1())
            .await
            .expect("ready snapshot");
        assert!(
            snapshot.summarized.contains(&callee.core.id),
            "a carried summary still counts as a summary"
        );

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![enriched(callee)],
                edges: Vec::new(),
            })
            .await
            .expect("the one new summary");
        assert_eq!(
            offered(&storage, &scope).await,
            StdHashSet::from([caller.core.id.clone()]),
            "the replaced node is no longer offered, and its caller is"
        );
    }

    #[derive(Debug)]
    struct RecorderError;

    impl fmt::Display for RecorderError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("recorder error")
        }
    }

    impl std::error::Error for RecorderError {}

    struct RecorderStore {
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        node_calls: AtomicUsize,
    }

    impl RecorderStore {
        fn new(nodes: Vec<Node>, edges: Vec<Edge>) -> Self {
            Self {
                nodes,
                edges,
                node_calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl EnrichmentStore for RecorderStore {
        type Error = RecorderError;

        async fn get_node(&self, _scope: &Scope, _id: &NodeId) -> Result<Node, Self::Error> {
            unreachable!("ready snapshot never point-reads nodes")
        }

        fn nodes(
            &self,
            _q: NodeQuery,
        ) -> futures::stream::BoxStream<'_, Result<Node, Self::Error>> {
            self.node_calls.fetch_add(1, Ordering::SeqCst);
            stream::iter(self.nodes.clone().into_iter().map(Ok)).boxed()
        }

        fn edges(
            &self,
            _q: EdgeQuery,
        ) -> futures::stream::BoxStream<'_, Result<Edge, Self::Error>> {
            stream::iter(self.edges.clone().into_iter().map(Ok)).boxed()
        }

        async fn apply(&self, _cs: ChangeSet) -> Result<hylla_model::ApplyReport, Self::Error> {
            unreachable!("ready snapshot is read-only")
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
        let policy = fixture_policy();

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
        let policy = fixture_policy();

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
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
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
        let policy = fixture_policy();

        let parent = node(&artifact, "parent", "file.Source", 1);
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

    /// Mixed-SCC regression: a malformed containment CYCLE holding one
    /// `registry.SlotAnchor` bookkeeping row and one summarizable decl collapses
    /// into ONE unit, so the pre-satisfied-marking alone could not keep the
    /// anchor out of dispatch (the unit is emitted because its decl member is
    /// unsatisfied). Only the summarizable member may be offered; the anchor
    /// still counts satisfied as a dependency.
    #[tokio::test]
    async fn mixed_scc_snapshot_preserves_original_members_and_projects_dispatch() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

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

        let snapshot = enrichment_ready_snapshot(&storage, &policy, &scope, pin1())
            .await
            .unwrap();
        assert_eq!(snapshot.candidates.len(), 1);
        let candidate = &snapshot.candidates[0];
        assert_eq!(
            StdHashSet::<NodeId>::from_iter(candidate.original_member_ids.iter().cloned()),
            StdHashSet::from([anchor.core.id.clone(), decl.core.id.clone()]),
            "authorization must see the original SCC before policy projection"
        );
        assert_eq!(candidate.dispatch.node_ids, vec![decl.core.id.clone()]);
        assert_eq!(
            snapshot
                .node_cores
                .keys()
                .cloned()
                .collect::<StdHashSet<_>>(),
            StdHashSet::from([anchor.core.id.clone(), decl.core.id.clone()])
        );
    }

    #[tokio::test]
    async fn dangling_edge_quarantines_its_visible_unit_but_keeps_independent_unit() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let affected = node(&artifact, "affected", "code.Function", 1);
        let independent = node(&artifact, "independent", "code.Function", 1);
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();
        let mut dangling = import_edge(&artifact, "affected", "ghost", 1);
        dangling.to = ghost.clone();
        let store = RecorderStore::new(vec![affected.clone(), independent.clone()], vec![dangling]);

        let snapshot = enrichment_ready_snapshot(&store, &policy, &scope, pin1())
            .await
            .expect("a dangling edge must fail closed locally, not fail the frontier");

        assert_eq!(snapshot.candidates.len(), 1);
        assert_eq!(
            snapshot.candidates[0].original_member_ids,
            vec![independent.core.id.clone()]
        );
        assert_eq!(
            snapshot.candidates[0].dispatch.node_ids,
            vec![independent.core.id.clone()]
        );
        assert!(snapshot.node_cores.contains_key(&affected.core.id));
        assert!(snapshot.node_cores.contains_key(&independent.core.id));
        assert!(!snapshot.node_cores.contains_key(&ghost));
    }

    #[tokio::test]
    async fn authorization_snapshot_drains_one_pinned_node_stream() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let only = node(&artifact, "only", "code.Function", 1);
        let store = RecorderStore::new(vec![only], Vec::new());

        let snapshot = enrichment_ready_snapshot(&store, &policy, &scope, pin1())
            .await
            .expect("snapshot");

        assert_eq!(snapshot.candidates.len(), 1);
        assert_eq!(store.node_calls.load(Ordering::SeqCst), 1);
    }

    /// The snapshot names every node a summary is owed for and which of them carry one, so a
    /// caller counts the work rather than deriving it; an ineligible node is in neither.
    #[tokio::test]
    async fn the_snapshot_names_what_is_owed_and_what_is_done() {
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();
        let parent = node(&artifact, "parent", "file.Source", 1);
        let mut child = node(&artifact, "child", "code.Function", 1);
        child.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        });
        let block = node(&artifact, "block_0", "code.Block", 1);
        let store = RecorderStore::new(
            vec![parent.clone(), child.clone(), block],
            vec![
                contains_edge(&artifact, "parent", "child", 1),
                contains_edge(&artifact, "parent", "block_0", 1),
            ],
        );

        let snapshot = enrichment_ready_snapshot(&store, &policy, &scope, pin1())
            .await
            .expect("snapshot");
        assert_eq!(
            snapshot.summarizable,
            BTreeSet::from([parent.core.id.clone(), child.core.id.clone()])
        );
        assert_eq!(snapshot.summarized, BTreeSet::from([child.core.id.clone()]));
    }

    #[tokio::test]
    async fn already_enriched_nodes_drop_out_of_the_frontier() {
        let storage = store().await;
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());
        let policy = fixture_policy();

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
