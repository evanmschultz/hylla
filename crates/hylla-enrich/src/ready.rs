//! The ready-queue query: which units of a fixed [`crate::plan::EnrichmentPlan`]
//! are dispatchable right now against a live enrichment-state snapshot.
//!
//! Kept separate from `plan.rs` because the plan's *structure* (units,
//! levels, dep edges) never changes once built, while the *state* being
//! checked against it (which nodes are already enriched or ineligible)
//! changes on every submission — the eval sketch's "recomputed cheaply from
//! enrichment_status counts, not cached across writes" note. A caller
//! (`hylla-enrich::handlers`, a later unit) is responsible for producing an
//! [`EnrichState`] from a real store read; this module has no `Storage`
//! dependency so the dispatch *decision* stays pure and unit-testable.

use std::collections::HashSet;

use hylla_model::NodeId;

use crate::plan::EnrichmentPlan;

/// A live snapshot of which nodes already satisfy a dependent's readiness
/// check: enriched, or classified enrichment-ineligible. Both count
/// identically for dispatch purposes (SPEC §7.1;
/// [`crate::policy::Eligibility::satisfies_containment`] is the same rule
/// applied to the containment gate) — this type doesn't distinguish which of
/// the two applies because no caller of `ready()` needs to.
///
/// Carries no lifetime beyond one `ready()` call, and holds no completion
/// record of its own: completion is durable on the node itself
/// (`Node::enrichment`, written by `hylla_submit_summary`), so
/// [`crate::handlers::ready::enrichment_ready`] rebuilds this set from a store
/// read every call. Caching it, or tracking completion anywhere but the graph,
/// would re-spend tokens on already-written summaries after a restart.
#[derive(Debug, Default, Clone)]
pub struct EnrichState {
    satisfied: HashSet<NodeId>,
}

impl EnrichState {
    /// An empty snapshot: nothing enriched or classified ineligible yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `id` as satisfying dependents' readiness checks (either it was
    /// just enriched, or classified enrichment-ineligible).
    pub fn mark_satisfied(&mut self, id: NodeId) {
        self.satisfied.insert(id);
    }

    /// Whether `id` currently satisfies a dependent's readiness check.
    pub fn is_satisfied(&self, id: &NodeId) -> bool {
        self.satisfied.contains(id)
    }
}

/// One dispatchable batch member: a unit whose every dependency is already
/// satisfied, so an agent (or the optional server-driven fast path) may
/// summarize it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyUnit {
    /// The node(s) to enrich together (see [`crate::plan::Unit::members`]).
    pub node_ids: Vec<NodeId>,
    /// The unit's dep-level, carried through for agent-facing presentation
    /// (e.g. `hylla_enrichment_ready`'s `level` field) — not used by the
    /// dispatch decision itself, which checks `dep_nodes` satisfaction
    /// directly rather than a level-index counter (this is what gives
    /// multi-root independence: two disjoint chains are never serialized
    /// behind one shared "current level").
    pub level: u32,
}

/// The current ready frontier: every unit across the whole plan that is not
/// yet satisfied but whose dependencies all are.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadyBatch {
    /// The dispatchable units, in no particular external ordering guarantee.
    pub units: Vec<ReadyUnit>,
}

impl EnrichmentPlan {
    /// Computes the current ready frontier against `state`.
    ///
    /// A unit is included when: (a) it is not already fully satisfied
    /// (skip re-offering finished work), and (b) every node in every other
    /// unit it depends on ([`crate::plan::Unit::dep_nodes`]) is satisfied.
    /// Because (b) is checked per-unit against the unit's own dependency
    /// set — not against a single global "current level" counter — two
    /// independent dependency chains become ready on their own schedules
    /// (multi-root independence): a fast chain is never held back waiting
    /// for an unrelated slow one to reach the same level.
    pub fn ready(&self, state: &EnrichState) -> ReadyBatch {
        let mut units = Vec::new();
        for unit in &self.units {
            let already_done = unit.members.iter().all(|m| state.is_satisfied(m));
            if already_done {
                continue;
            }
            let deps_satisfied = unit.dep_nodes.iter().all(|d| state.is_satisfied(d));
            if deps_satisfied {
                units.push(ReadyUnit {
                    node_ids: unit.members.clone(),
                    level: unit.level,
                });
            }
        }
        ReadyBatch { units }
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn id(segment: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(segment).build()
    }

    /// Every node in these graphs carries a summary, so every dependency is a
    /// level step.
    fn all_summarized() -> HashSet<NodeId> {
        HashSet::new()
    }

    fn node(id: NodeId) -> NodeCore {
        NodeCore {
            id,
            scope: Scope::Artifact(artifact()),
            kind: "code.Function".into(),
            name: "x".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        }
    }

    #[test]
    fn leaf_with_no_deps_is_ready_immediately() {
        let leaf = id("leaf");
        let nodes = [node(leaf.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &[], &all_summarized()).unwrap();

        let batch = plan.ready(&EnrichState::new());
        assert_eq!(batch.units.len(), 1);
        assert_eq!(batch.units[0].node_ids, vec![leaf]);
        assert_eq!(batch.units[0].level, 0);
    }

    #[test]
    fn dependent_is_not_ready_until_its_dependency_is_satisfied() {
        let leaf = id("leaf");
        let root = id("root");
        let nodes = [node(leaf.clone()), node(root.clone())];
        let deps = vec![(root.clone(), leaf.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();

        let empty = EnrichState::new();
        let batch = plan.ready(&empty);
        assert_eq!(batch.units.len(), 1);
        assert_eq!(batch.units[0].node_ids, vec![leaf.clone()]);

        let mut state = EnrichState::new();
        state.mark_satisfied(leaf);
        let batch = plan.ready(&state);
        assert_eq!(batch.units.len(), 1);
        assert_eq!(batch.units[0].node_ids, vec![root]);
    }

    #[test]
    fn already_satisfied_unit_drops_out_of_the_frontier() {
        let leaf = id("leaf");
        let nodes = [node(leaf.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &[], &all_summarized()).unwrap();

        let mut state = EnrichState::new();
        state.mark_satisfied(leaf);
        let batch = plan.ready(&state);
        assert!(batch.units.is_empty());
    }

    /// Levels never schedule: a deep unit whose own deps are all satisfied is
    /// offered in the same frontier as a level-0 unit, while an unrelated
    /// lower-level unit is still pending. A "lowest unfinished level first"
    /// gate would withhold the deep unit and fail here.
    #[test]
    fn ready_offers_high_level_while_unrelated_low_level_pending() {
        let deep: Vec<NodeId> = (0..=15).map(|i| id(&format!("deep{i}"))).collect();
        let fresh = id("fresh");
        let slow_leaf = id("slow_leaf");
        let slow_parent = id("slow_parent");

        let mut nodes: Vec<NodeCore> = deep.iter().cloned().map(node).collect();
        nodes.extend([
            node(fresh.clone()),
            node(slow_leaf.clone()),
            node(slow_parent.clone()),
        ]);
        let mut deps: Vec<(NodeId, NodeId)> = deep
            .windows(2)
            .map(|w| (w[1].clone(), w[0].clone()))
            .collect();
        deps.push((slow_parent.clone(), slow_leaf.clone()));
        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();
        assert_eq!(plan.level_of(&deep[15]), Some(15));
        assert_eq!(plan.level_of(&slow_parent), Some(1));

        let mut state = EnrichState::new();
        for done in &deep[..15] {
            state.mark_satisfied(done.clone());
        }

        let batch = plan.ready(&state);
        let mut offered: Vec<(NodeId, u32)> = batch
            .units
            .iter()
            .flat_map(|u| u.node_ids.iter().map(move |n| (n.clone(), u.level)))
            .collect();
        offered.sort();
        let mut expected = vec![(deep[15].clone(), 15), (fresh, 0), (slow_leaf, 0)];
        expected.sort();
        assert_eq!(offered, expected);
        assert!(
            !offered.iter().any(|(n, _)| n == &slow_parent),
            "unrelated level-1 unit stays pending on its own dep"
        );
    }

    #[test]
    fn scc_unit_dispatches_as_one_batch_member() {
        let a = id("a");
        let b = id("b");
        let nodes = [node(a.clone()), node(b.clone())];
        let deps = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();

        let batch = plan.ready(&EnrichState::new());
        assert_eq!(batch.units.len(), 1);
        let mut node_ids = batch.units[0].node_ids.clone();
        node_ids.sort();
        let mut expected = vec![a, b];
        expected.sort();
        assert_eq!(node_ids, expected);
    }
}

/// Crash-recovery leg (HYLLA.md §1): a restart must re-emit ONLY the nodes
/// still lacking a summary. Real on-disk SQLite, connection dropped and
/// reopened — an in-memory store cannot falsify durability, and a reasoned
/// argument is not the evidence this contract asks for.
#[cfg(test)]
mod durable_completion_survives_restart {
    use std::collections::BTreeSet;

    use hylla_model::{
        ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node, NodeCore,
        NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::test_artifact;
    use pretty_assertions::assert_eq;

    use crate::handlers::ready::enrichment_ready;
    use crate::policy::fixture_policy;

    const PIN: i64 = 1;

    fn node(artifact: &hylla_model::ArtifactRef, segment: &str, kind: &str) -> Node {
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
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::committed(PIN).unwrap()),
            enrichment: None,
        }
    }

    fn contains(artifact: &hylla_model::ArtifactRef, from: &str, to: &str) -> Edge {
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
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::committed(PIN).unwrap()),
        }
    }

    fn imports(artifact: &hylla_model::ArtifactRef, from: &str, to: &str) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::committed(PIN).unwrap()),
        }
    }

    fn summarized(node: &Node) -> Node {
        let mut node = node.clone();
        node.enrichment = Some(Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "tokens already spent on this one".to_string(),
        });
        node
    }

    async fn ready_ids(storage: &SqliteStorage, scope: &Scope) -> BTreeSet<NodeId> {
        enrichment_ready(
            storage,
            &fixture_policy(),
            scope,
            SnapshotPredicate::at(Snapshot::committed(PIN).unwrap()),
        )
        .await
        .expect("ready feed")
        .units
        .into_iter()
        .flat_map(|u| u.node_ids)
        .collect()
    }

    #[tokio::test]
    async fn restart_re_emits_only_the_unsummarized_node() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("corpus.db");
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let file = node(&artifact, "file", "file.Source");
        let a = node(&artifact, "a", "code.Function");
        let b = node(&artifact, "b", "code.Function");

        {
            let storage = SqliteStorage::open_local(&db).await.expect("open");
            storage.ensure_schema().await.expect("schema");
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    position: hylla_test_support::fixtures::fixture_position(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![file.clone(), a.clone(), b.clone()],
                    edges: vec![
                        contains(&artifact, "file", "a"),
                        contains(&artifact, "file", "b"),
                    ],
                })
                .await
                .expect("apply fixture");

            assert_eq!(
                ready_ids(&storage, &scope).await,
                BTreeSet::from([a.core.id.clone(), b.core.id.clone()])
            );

            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    position: hylla_test_support::fixtures::fixture_position(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![summarized(&a)],
                    edges: Vec::new(),
                })
                .await
                .expect("apply summary");
        }

        // Connection dropped: every in-process readiness set is gone.
        let storage = SqliteStorage::open_local(&db).await.expect("reopen");
        storage.ensure_schema().await.expect("schema");

        // `a` is not re-offered (its summary is durable); `file` is still
        // blocked on `b`, so exactly one node is re-emitted, not three.
        assert_eq!(
            ready_ids(&storage, &scope).await,
            BTreeSet::from([b.core.id.clone()])
        );
    }

    /// A cycle collapses into ONE unit, so the unit stays unsatisfied while any
    /// member is unsummarized and `ready()` re-emits every member. Suppressing
    /// the whole unit instead would deadlock the cycle, so the finished member
    /// must be stripped at emission.
    #[tokio::test]
    async fn cycle_re_emits_only_its_unsummarized_member() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("corpus.db");
        let artifact = test_artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a", "file.Source");
        let b = node(&artifact, "b", "file.Source");

        {
            let storage = SqliteStorage::open_local(&db).await.expect("open");
            storage.ensure_schema().await.expect("schema");
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    position: hylla_test_support::fixtures::fixture_position(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![a.clone(), b.clone()],
                    edges: vec![imports(&artifact, "a", "b"), imports(&artifact, "b", "a")],
                })
                .await
                .expect("apply fixture");

            assert_eq!(
                ready_ids(&storage, &scope).await,
                BTreeSet::from([a.core.id.clone(), b.core.id.clone()])
            );

            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    position: hylla_test_support::fixtures::fixture_position(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![summarized(&a)],
                    edges: Vec::new(),
                })
                .await
                .expect("apply summary");
        }

        let storage = SqliteStorage::open_local(&db).await.expect("reopen");
        storage.ensure_schema().await.expect("schema");

        assert_eq!(
            ready_ids(&storage, &scope).await,
            BTreeSet::from([b.core.id.clone()])
        );
    }
}
