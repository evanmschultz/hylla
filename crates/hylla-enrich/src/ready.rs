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
        }
    }

    #[test]
    fn leaf_with_no_deps_is_ready_immediately() {
        let leaf = id("leaf");
        let nodes = [node(leaf.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &[]).unwrap();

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
        let plan = EnrichmentPlan::from_graph(&nodes, &deps).unwrap();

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
        let plan = EnrichmentPlan::from_graph(&nodes, &[]).unwrap();

        let mut state = EnrichState::new();
        state.mark_satisfied(leaf);
        let batch = plan.ready(&state);
        assert!(batch.units.is_empty());
    }

    #[test]
    fn scc_unit_dispatches_as_one_batch_member() {
        let a = id("a");
        let b = id("b");
        let nodes = [node(a.clone()), node(b.clone())];
        let deps = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        let plan = EnrichmentPlan::from_graph(&nodes, &deps).unwrap();

        let batch = plan.ready(&EnrichState::new());
        assert_eq!(batch.units.len(), 1);
        let mut node_ids = batch.units[0].node_ids.clone();
        node_ids.sort();
        let mut expected = vec![a, b];
        expected.sort();
        assert_eq!(node_ids, expected);
    }
}
