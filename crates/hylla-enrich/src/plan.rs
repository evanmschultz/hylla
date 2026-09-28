//! Dep-leveled enrichment planning — the read-side scheduler agents (and,
//! optionally, the server-driven fast path) consume to know which nodes are
//! safe to summarize right now.
//!
//! An [`EnrichmentPlan`] is built once from the corpus's dependency graph
//! (`docs/archive/RUST_REWRITE_EVALUATION.md` `EnrichmentPlan::from_graph` sketch):
//! nodes are grouped into [`Unit`]s (an SCC-collapsed batch — usually one
//! node, but a whole mutually-recursive cycle when [`crate::scc`] finds one)
//! and each unit is assigned a bottom-up dep-level. [`crate::ready::ready`]
//! (the `impl EnrichmentPlan` block in [`crate::ready`]) then answers "what
//! is dispatchable *right now*" against a live [`crate::ready::EnrichState`]
//! snapshot — the plan's structure never changes across calls, only the
//! state being checked against it does.

use std::collections::{HashMap, HashSet};

use hylla_model::{NodeCore, NodeId};
use thiserror::Error;

use crate::scc::{LevelError, condense};

/// One SCC-collapsed enrichment batch: either a single node, or (when a
/// genuine dependency cycle exists) every member of the cycle together,
/// since none of them can be considered independently "ready" before the
/// others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The node(s) this unit enriches together. Length 1 for the common
    /// case; length > 1 only for a mutually-recursive SCC.
    pub members: Vec<NodeId>,
    /// Bottom-up dep-level, exactly as
    /// [`crate::scc::Condensation::compute_levels`] defines it: `0` for a unit
    /// with no dependencies, and a step above every summary-bearing unit it
    /// depends on.
    pub level: u32,
    /// The flattened union of every node in every *other* unit this unit
    /// depends on (edges internal to this unit's own SCC are excluded — see
    /// [`crate::scc::Condensation::depends_on`]). A unit is dispatchable
    /// once every node here is enriched or enrichment-ineligible; see
    /// [`crate::ready`].
    pub dep_nodes: Vec<NodeId>,
}

/// Errors constructing an [`EnrichmentPlan`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// A dependency edge referenced a `NodeId` that isn't in the plan's own
    /// node set — fail loud here rather than silently dropping the edge
    /// (which [`condense`] would otherwise do, since it has no node index
    /// to attach an edge to an unknown id).
    #[error("dependency edge references node {0} which is not in the plan's node set")]
    UnknownDependencyNode(NodeId),
    /// The dependency graph has a cycle spanning multiple distinct
    /// components rather than being contained within one SCC — see
    /// [`LevelError::ResidualCycle`]. Unreachable through a *correct*
    /// `tarjan_scc` condensation (any true cycle is always collapsed into
    /// one component first); kept as a typed, fail-loud outcome rather than
    /// an internal `panic!`/`unwrap()` per the workspace error policy.
    #[error("dependency graph has a cross-component cycle: {0}")]
    CrossComponentCycle(#[from] LevelError),
}

/// A dep-leveled enrichment plan over a fixed set of nodes and dependency
/// edges.
///
/// Built once via [`EnrichmentPlan::from_graph`]; the ready-queue query
/// (`ready()`, in [`crate::ready`]) is a cheap read against this fixed
/// structure plus a live [`crate::ready::EnrichState`] snapshot — recomputed
/// per call rather than incrementally maintained, matching the eval
/// sketch's "recomputed cheaply from enrichment_status counts, not cached
/// across writes" note.
#[derive(Debug, Clone)]
pub struct EnrichmentPlan {
    pub(crate) units: Vec<Unit>,
    pub(crate) node_unit: HashMap<NodeId, usize>,
}

impl EnrichmentPlan {
    /// Builds a plan from every node that is a candidate enrichment target
    /// and the dependency edges among them.
    ///
    /// `deps` is a list of `(depender, dependency)` pairs: `depender`
    /// cannot be enriched until `dependency` is (already enriched, or
    /// classified enrichment-ineligible — see [`crate::policy`]). Every
    /// endpoint of every edge must be present in `nodes`; an edge that
    /// references an unknown node is a caller bug (a dangling dependency
    /// reference), reported as [`PlanError::UnknownDependencyNode`] rather
    /// than silently ignored, so a corpus-graph construction bug surfaces
    /// immediately instead of producing a plan that is silently missing an
    /// ordering constraint.
    ///
    /// `never_summarized` names the nodes no summary will ever be written for
    /// — enrichment-ineligible rows. They are ordinary members of the
    /// dependency graph, so dispatch is unchanged, but they add no step to a
    /// dependant's [`Unit::level`]: the caller is the one place that classifies
    /// eligibility, so the frontier and the levels cannot disagree about what
    /// a dependency is.
    pub fn from_graph(
        nodes: &[NodeCore],
        deps: &[(NodeId, NodeId)],
        never_summarized: &HashSet<NodeId>,
    ) -> Result<Self, PlanError> {
        let ids: Vec<NodeId> = nodes.iter().map(|n| n.id.clone()).collect();
        let known: HashSet<&NodeId> = ids.iter().collect();
        for (from, to) in deps {
            if !known.contains(from) {
                return Err(PlanError::UnknownDependencyNode(from.clone()));
            }
            if !known.contains(to) {
                return Err(PlanError::UnknownDependencyNode(to.clone()));
            }
        }

        let condensation = condense(&ids, deps);
        let depends_on = condensation.depends_on(deps);
        let bears_level: Vec<bool> = (0..condensation.len())
            .map(|idx| {
                condensation
                    .members(idx)
                    .iter()
                    .any(|member| !never_summarized.contains(member))
            })
            .collect();
        let levels = condensation.compute_levels(&depends_on, &bears_level)?;

        let mut units = Vec::with_capacity(condensation.len());
        let mut node_unit = HashMap::with_capacity(ids.len());
        for idx in 0..condensation.len() {
            let members = condensation.members(idx).to_vec();
            for member in &members {
                node_unit.insert(member.clone(), idx);
            }
            let dep_nodes: Vec<NodeId> = depends_on[idx]
                .iter()
                .flat_map(|&dep_idx| condensation.members(dep_idx).iter().cloned())
                .collect();
            units.push(Unit {
                members,
                level: levels[idx],
                dep_nodes,
            });
        }

        Ok(Self { units, node_unit })
    }

    /// Every unit in the plan, in no particular external ordering guarantee
    /// beyond what [`EnrichmentPlan::from_graph`] internally produced.
    pub fn units(&self) -> &[Unit] {
        &self.units
    }

    /// The dep-level of the unit containing `id`, if `id` is part of this
    /// plan.
    pub fn level_of(&self, id: &NodeId) -> Option<u32> {
        self.node_unit.get(id).map(|&idx| self.units[idx].level)
    }

    /// The highest level present in the plan, or `None` for an empty plan.
    pub fn max_level(&self) -> Option<u32> {
        self.units.iter().map(|u| u.level).max()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet as StdHashSet;

    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ready::EnrichState;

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
        use hylla_model::Scope;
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

    /// Acceptance behavior 1: `from_graph` dep-levels a simple chain,
    /// leveling from leaves (no deps) up to the root.
    #[test]
    fn from_graph_dep_levels_a_chain() {
        let leaf = id("leaf");
        let mid = id("mid");
        let root = id("root");
        let nodes = [node(leaf.clone()), node(mid.clone()), node(root.clone())];
        let deps = vec![(root.clone(), mid.clone()), (mid.clone(), leaf.clone())];

        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();

        assert_eq!(plan.level_of(&leaf), Some(0));
        assert_eq!(plan.level_of(&mid), Some(1));
        assert_eq!(plan.level_of(&root), Some(2));
        assert_eq!(plan.max_level(), Some(2));
    }

    /// Acceptance behavior 2: a genuine dependency cycle (mutual recursion)
    /// collapses into ONE unit via Tarjan SCC, so both members share a
    /// level and dispatch together rather than deadlocking each other.
    #[test]
    fn scc_collapse_merges_mutually_recursive_nodes_into_one_unit() {
        let a = id("a");
        let b = id("b");
        let nodes = [node(a.clone()), node(b.clone())];
        let deps = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];

        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();

        assert_eq!(plan.units().len(), 1);
        let unit = &plan.units()[0];
        let members: StdHashSet<&NodeId> = unit.members.iter().collect();
        assert_eq!(members, StdHashSet::from([&a, &b]));
        assert_eq!(plan.level_of(&a), plan.level_of(&b));
    }

    /// Acceptance behavior 3: `ready()` yields dep-leveled batches, and
    /// multiple independent roots each become ready as soon as their OWN
    /// (disjoint) dependency chain is satisfied — neither waits on the
    /// other's chain.
    #[test]
    fn ready_respects_multi_root_independence() {
        // Two disjoint chains: leaf1 -> root1, leaf2 -> root2.
        let leaf1 = id("leaf1");
        let root1 = id("root1");
        let leaf2 = id("leaf2");
        let root2 = id("root2");
        let nodes = [
            node(leaf1.clone()),
            node(root1.clone()),
            node(leaf2.clone()),
            node(root2.clone()),
        ];
        let deps = vec![
            (root1.clone(), leaf1.clone()),
            (root2.clone(), leaf2.clone()),
        ];
        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap();

        // Nothing enriched yet: only the two leaves are ready (both roots
        // still have an unsatisfied dependency).
        let empty_state = EnrichState::default();
        let batch = plan.ready(&empty_state);
        let ready_ids: StdHashSet<&NodeId> =
            batch.units.iter().flat_map(|u| u.node_ids.iter()).collect();
        assert_eq!(ready_ids, StdHashSet::from([&leaf1, &leaf2]));

        // Enrich only leaf1: root1 becomes ready while root2 stays blocked
        // on leaf2 — proves the two chains are scheduled independently, not
        // serially by a single shared level counter.
        let mut state = EnrichState::default();
        state.mark_satisfied(leaf1.clone());
        let batch = plan.ready(&state);
        let ready_ids: StdHashSet<&NodeId> =
            batch.units.iter().flat_map(|u| u.node_ids.iter()).collect();
        assert_eq!(ready_ids, StdHashSet::from([&root1, &leaf2]));
    }

    /// Acceptance behavior 4: a cycle that spans multiple DISTINCT
    /// components (not folded into a single SCC) is fail-loud, never a
    /// silent wrong level or an infinite loop. A correct `tarjan_scc`
    /// condensation can never itself produce this shape (any real cycle
    /// among the input nodes/edges is always collapsed into one component
    /// first) — this test exercises the underlying invariant check
    /// directly against a hand-built cross-component relation, which is
    /// the literal shape "a cross-level cycle not inside an SCC" describes.
    #[test]
    fn residual_cycle_across_components_is_fail_loud() {
        use std::collections::HashMap as StdHashMap;

        use crate::scc::Condensation;

        let a = id("a");
        let b = id("b");
        let condensation = Condensation {
            components: vec![vec![a], vec![b]],
            component_of: StdHashMap::new(),
        };
        let depends_on = vec![StdHashSet::from([1]), StdHashSet::from([0])];

        let err = condensation
            .compute_levels(&depends_on, &[true, true])
            .unwrap_err();
        assert!(matches!(err, LevelError::ResidualCycle { .. }));
    }

    #[test]
    fn unknown_dependency_endpoint_is_fail_loud() {
        let a = id("a");
        let ghost = id("ghost");
        let nodes = [node(a.clone())];
        let deps = vec![(a.clone(), ghost.clone())];

        let err = EnrichmentPlan::from_graph(&nodes, &deps, &all_summarized()).unwrap_err();
        assert_eq!(err, PlanError::UnknownDependencyNode(ghost));
    }
}
