//! Strongly-connected-component condensation over a dependency graph.
//!
//! Mutually-recursive nodes (e.g. two functions that call each other) cannot
//! be enriched strictly bottom-up: neither can be considered "done" before
//! the other. Collapsing each strongly connected component (SCC) into one
//! condensation node turns an arbitrary directed dependency graph into a DAG
//! whose nodes are either a single node or a cycle-of-nodes to be enriched
//! together as one atomic batch (`docs/archive/RUST_REWRITE_EVALUATION.md`
//! `EnrichmentPlan` sketch: "Tarjan SCC condensation … pre-satisfied nodes
//! are never units"). `petgraph::algo::tarjan_scc` does the actual
//! computation; this module wraps it with the level-numbering [`plan`] needs
//! and a defensive fail-loud check on the DAG invariant that condensation is
//! supposed to guarantee.
//!
//! [`plan`]: crate::plan

use std::collections::{HashMap, HashSet};

use hylla_model::NodeId;
use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use thiserror::Error;

/// Errors computing dep-levels over a [`Condensation`].
///
/// The single variant is, by construction, unreachable through
/// [`condense`]'s own output (`tarjan_scc` always yields a true DAG of
/// components), but [`Condensation::compute_levels`] takes the
/// depends-on relation as a plain parameter rather than assuming its own
/// invariant — per the workspace's fail-loud rule, a level computation that
/// discovers a component whose dependency hasn't been leveled yet reports
/// that as a typed error instead of panicking on `unwrap()` or looping
/// forever. See `plan::tests::residual_cycle_across_components_is_fail_loud`
/// for a direct (hand-built, non-`tarjan_scc`) exercise of this path — the
/// literal manifestation of "a cross-level cycle not inside an SCC".
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum LevelError {
    /// Two or more distinct components mutually depend on each other — a
    /// cycle spanning components rather than being contained within one, so
    /// no valid bottom-up level ordering exists for them.
    #[error(
        "dependency graph has a cycle across distinct components (component {a} <-> component {b}); this can only happen via a malformed depends-on relation, since a correct SCC condensation is always a DAG"
    )]
    ResidualCycle {
        /// One component involved in the unresolved cross-component cycle.
        a: usize,
        /// The other component it mutually depends on.
        b: usize,
    },
}

/// A dependency graph collapsed into its strongly connected components.
///
/// `components[i]` is the `i`-th SCC's member `NodeId`s, in the order
/// `tarjan_scc` returns them: **reverse topological order**, i.e. a
/// component with no outgoing dependency edges (a leaf dependency — nothing
/// else must finish before it) always appears *before* any component that
/// depends on it. That ordering is exactly bottom-up dep order, which
/// [`Condensation::compute_levels`] relies on: by the time component `i` is
/// processed, every component it depends on has an index it already
/// processed *earlier* in this same vector.
#[derive(Debug, Clone)]
pub struct Condensation {
    pub(crate) components: Vec<Vec<NodeId>>,
    pub(crate) component_of: HashMap<NodeId, usize>,
}

/// Collapses `nodes` and the `deps` dependency edges (`(depender,
/// dependency)` pairs — `depender` cannot be enriched until `dependency`
/// is) into their strongly connected components.
///
/// Edges referencing a `NodeId` outside `nodes` are silently absent from the
/// resulting graph (there is no node index to attach them to); callers that
/// must reject unknown references entirely validate `deps` against `nodes`
/// themselves before calling this — see `plan::EnrichmentPlan::from_graph`,
/// which does exactly that so the check happens once, at the entry point,
/// rather than being duplicated here.
pub fn condense(nodes: &[NodeId], deps: &[(NodeId, NodeId)]) -> Condensation {
    let mut graph = DiGraph::<NodeId, ()>::new();
    let mut index_of: HashMap<NodeId, NodeIndex> = HashMap::with_capacity(nodes.len());
    for node in nodes {
        let idx = graph.add_node(node.clone());
        index_of.insert(node.clone(), idx);
    }
    for (from, to) in deps {
        if let (Some(&f), Some(&t)) = (index_of.get(from), index_of.get(to)) {
            graph.add_edge(f, t, ());
        }
    }

    let sccs = tarjan_scc(&graph);
    let mut component_of = HashMap::with_capacity(nodes.len());
    let mut components = Vec::with_capacity(sccs.len());
    for (idx, scc) in sccs.into_iter().enumerate() {
        let members: Vec<NodeId> = scc.into_iter().map(|ix| graph[ix].clone()).collect();
        for member in &members {
            component_of.insert(member.clone(), idx);
        }
        components.push(members);
    }
    Condensation {
        components,
        component_of,
    }
}

impl Condensation {
    /// Number of components (SCCs) in this condensation.
    pub fn len(&self) -> usize {
        self.components.len()
    }

    /// Whether this condensation has zero components (i.e. `nodes` was empty).
    pub fn is_empty(&self) -> bool {
        self.components.is_empty()
    }

    /// The component index a given node belongs to, if it was part of the
    /// graph `condense` was built from.
    pub fn component_of(&self, id: &NodeId) -> Option<usize> {
        self.component_of.get(id).copied()
    }

    /// The member `NodeId`s of component `idx`.
    pub fn members(&self, idx: usize) -> &[NodeId] {
        &self.components[idx]
    }

    /// For each component, the set of *other* distinct components it
    /// depends on (a `depender -> dependency` edge whose endpoints land in
    /// different components contributes one entry; an edge internal to one
    /// component is dropped, since that component's members co-enrich as a
    /// single atomic unit and do not gate each other).
    pub(crate) fn depends_on(&self, deps: &[(NodeId, NodeId)]) -> Vec<HashSet<usize>> {
        let mut out = vec![HashSet::new(); self.components.len()];
        for (from, to) in deps {
            if let (Some(&cf), Some(&ct)) = (self.component_of.get(from), self.component_of.get(to))
                && cf != ct
            {
                out[cf].insert(ct);
            }
        }
        out
    }

    /// Computes each component's dep-level: `0` when it depends on no other
    /// component, else `max(level(dep) + step(dep))` over every component it
    /// depends on.
    ///
    /// `step` is 1 for a component `bears_level` marks summary-bearing and 0
    /// otherwise, so a component that will never carry a summary is
    /// TRANSPARENT — it passes its own level up unchanged. A level counts
    /// summary accumulation, and nothing accumulates across a node that
    /// produces no summary: a graph-only statement inside a function, a
    /// bookkeeping row, or a stub standing for the standard library, none of
    /// which count against level 0 (DL-348 item 2). Such a component stays in
    /// the relation so the frontier's own derivation is untouched.
    ///
    /// `depends_on` is normally [`Condensation::depends_on`]'s own output
    /// for this same condensation, but is taken as a parameter (rather than
    /// recomputed from `deps` internally) so the fail-loud path is directly
    /// unit-testable with a hand-built relation that violates the DAG
    /// invariant `tarjan_scc` would otherwise always uphold.
    pub(crate) fn compute_levels(
        &self,
        depends_on: &[HashSet<usize>],
        bears_level: &[bool],
    ) -> Result<Vec<u32>, LevelError> {
        let n = self.components.len();
        let mut level: Vec<Option<u32>> = vec![None; n];
        for idx in 0..n {
            let mut lvl = 0u32;
            for &dep_idx in &depends_on[idx] {
                // `condense`'s reverse-topological component order
                // guarantees `dep_idx` was already leveled by the time
                // we reach `idx` (`dep_idx` is strictly "earlier" in
                // dependency order). If it wasn't, `depends_on` was
                // built from something other than a true DAG condensation
                // — a cross-component cycle — and we fail loudly rather
                // than propagate a bogus level or loop.
                let dep_level =
                    level[dep_idx].ok_or(LevelError::ResidualCycle { a: idx, b: dep_idx })?;
                let step = u32::from(bears_level[dep_idx]);
                lvl = lvl.max(dep_level.saturating_add(step));
            }
            level[idx] = Some(lvl);
        }
        Ok(level
            .into_iter()
            .map(|l| l.expect("every index was set in the loop above"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    fn id(segment: &str) -> NodeId {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeIdBuilder::new(&artifact).segment(segment).build()
    }

    #[test]
    fn mutually_recursive_nodes_collapse_into_one_component() {
        let a = id("a");
        let b = id("b");
        // a depends on b, b depends on a: a genuine cycle.
        let deps = vec![(a.clone(), b.clone()), (b.clone(), a.clone())];
        let condensation = condense(&[a.clone(), b.clone()], &deps);

        assert_eq!(condensation.len(), 1);
        assert_eq!(condensation.component_of(&a), condensation.component_of(&b));
    }

    #[test]
    fn acyclic_nodes_each_get_their_own_component() {
        let a = id("a");
        let b = id("b");
        let c = id("c");
        // a -> b -> c, no cycle.
        let deps = vec![(a.clone(), b.clone()), (b.clone(), c.clone())];
        let condensation = condense(&[a.clone(), b.clone(), c.clone()], &deps);

        assert_eq!(condensation.len(), 3);
        assert_ne!(condensation.component_of(&a), condensation.component_of(&b));
        assert_ne!(condensation.component_of(&b), condensation.component_of(&c));
    }

    #[test]
    fn linear_chain_levels_increase_toward_the_root() {
        let leaf = id("leaf");
        let mid = id("mid");
        let root = id("root");
        // root depends on mid, mid depends on leaf.
        let deps = vec![(root.clone(), mid.clone()), (mid.clone(), leaf.clone())];
        let condensation = condense(&[leaf.clone(), mid.clone(), root.clone()], &deps);
        let depends_on = condensation.depends_on(&deps);
        let bears = vec![true; condensation.len()];
        let levels = condensation.compute_levels(&depends_on, &bears).unwrap();

        let leaf_level = levels[condensation.component_of(&leaf).unwrap()];
        let mid_level = levels[condensation.component_of(&mid).unwrap()];
        let root_level = levels[condensation.component_of(&root).unwrap()];
        assert_eq!(leaf_level, 0);
        assert_eq!(mid_level, 1);
        assert_eq!(root_level, 2);
    }

    /// A component that carries no summary adds no step: the chain reads as
    /// though it were not there, and a node whose only dependency is one is
    /// still level 0.
    #[test]
    fn a_component_bearing_no_level_is_transparent() {
        let leaf = id("leaf");
        let piece = id("piece");
        let root = id("root");
        let deps = vec![(root.clone(), piece.clone()), (piece.clone(), leaf.clone())];
        let condensation = condense(&[leaf.clone(), piece.clone(), root.clone()], &deps);
        let depends_on = condensation.depends_on(&deps);
        let mut bears = vec![true; condensation.len()];
        bears[condensation.component_of(&piece).unwrap()] = false;
        let levels = condensation.compute_levels(&depends_on, &bears).unwrap();

        assert_eq!(levels[condensation.component_of(&leaf).unwrap()], 0);
        assert_eq!(levels[condensation.component_of(&piece).unwrap()], 1);
        assert_eq!(levels[condensation.component_of(&root).unwrap()], 1);
    }

    /// The whole reason a Go function reading `return side * side` is level 0:
    /// its only dependency is the statement node it contains, which is never
    /// summarized.
    #[test]
    fn a_node_whose_only_dependency_bears_no_level_is_level_zero() {
        let function = id("function");
        let statement = id("statement");
        let deps = vec![(function.clone(), statement.clone())];
        let condensation = condense(&[function.clone(), statement.clone()], &deps);
        let depends_on = condensation.depends_on(&deps);
        let mut bears = vec![true; condensation.len()];
        bears[condensation.component_of(&statement).unwrap()] = false;
        let levels = condensation.compute_levels(&depends_on, &bears).unwrap();

        assert_eq!(levels[condensation.component_of(&function).unwrap()], 0);
    }

    #[test]
    fn hand_built_cross_component_cycle_is_fail_loud() {
        // Two DISTINCT components (not merged by tarjan_scc — this relation
        // is hand-built, not derived from `condense`) that mutually depend
        // on each other: the literal "cross-level cycle not inside an SCC"
        // scenario. compute_levels must reject it rather than loop or
        // silently emit a wrong level.
        let a = id("a");
        let b = id("b");
        let condensation = Condensation {
            components: vec![vec![a], vec![b]],
            component_of: HashMap::new(), // unused by compute_levels directly
        };
        let depends_on = vec![HashSet::from([1]), HashSet::from([0])];

        let err = condensation
            .compute_levels(&depends_on, &[true, true])
            .unwrap_err();
        assert!(matches!(err, LevelError::ResidualCycle { .. }));
    }

    #[test]
    fn empty_graph_has_no_components() {
        let condensation = condense(&[], &[]);
        assert!(condensation.is_empty());
        assert!(condensation.compute_levels(&[], &[]).unwrap().is_empty());
    }
}
