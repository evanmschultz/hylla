//! The containment-completeness gate — the single authoritative check that a
//! node's containment children are all summarized (or classified
//! ineligible) before that node itself may be summarized.
//!
//! This is a direct, pure port of the Go MVP's `enforce.go` readiness check
//! (`docs/archive/RUST_REWRITE_EVALUATION.md` "concept-analogy" trait sketch), with
//! one structural fix: v1 duplicated this logic between `enforce.go` and
//! `containmentReadiness`, so the two could (and did) drift. In this crate
//! there is exactly one function or every caller (`hylla_submit_summary`'s
//! server-side re-check and any client-side pre-flight) — see
//! `docs/archive/RUST_REWRITE_EVALUATION.md` "ONE gated write path" note.
//!
//! Kept pure (no `Storage` dependency, no async) so it is trivially
//! table-testable and so the gate's *decision* is decoupled from *how* the
//! children/summaries were fetched — `hylla-enrich::handlers` (a later unit)
//! is responsible for the store-backed read that assembles these arguments.

use std::collections::{HashMap, HashSet};

use hylla_model::NodeId;
use thiserror::Error;

/// The gate's verdict when a node is not yet eligible for enrichment.
///
/// Carries the specific first-offending child (deterministically, by sorted
/// `NodeId` order — see [`containment_complete`]) rather than just "some
/// child is missing", so a caller can report exactly what is blocking
/// submission instead of forcing the agent to re-diff the whole child set.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GateError {
    /// At least one containment child of `parent` has neither a summary nor
    /// an ineligible classification yet. `child` is the lexicographically
    /// smallest such `NodeId`, chosen deterministically so repeated calls
    /// against the same (unmodified) state always report the same
    /// offender — the Go MVP's `enforce.go` "sorted first-offender"
    /// behavior this ports.
    #[error("containment child {child} of {parent} is not yet summarized")]
    UnsummarizedChild { parent: NodeId, child: NodeId },
}

/// Checks whether every containment child of `node` is ready to ground a
/// summary of `node` itself: each child must either already have a summary
/// in `summaries`, or be in the `ineligible` set (SPEC §4.14's
/// "ineligible counts as satisfied" rule — see
/// [`crate::policy::Eligibility::satisfies_containment`]).
///
/// `children` is expected to be exactly the node's direct containment
/// children (the caller is responsible for resolving that set from the
/// graph; this function does not itself walk containment edges). A node
/// with zero containment children trivially passes — leaf declarations have
/// no children to wait on.
///
/// Returns the deterministic first-offending child on failure: `children`
/// need not arrive pre-sorted, so this sorts the unsatisfied subset before
/// picking the minimum, guaranteeing a stable, reproducible error across
/// calls regardless of iteration order in the caller's child listing.
pub fn containment_complete(
    node: &NodeId,
    children: &[NodeId],
    summaries: &HashMap<NodeId, &str>,
    ineligible: &HashSet<NodeId>,
) -> Result<(), GateError> {
    let mut unsatisfied: Vec<&NodeId> = children
        .iter()
        .filter(|child| !ineligible.contains(*child) && !summaries.contains_key(*child))
        .collect();
    unsatisfied.sort();

    match unsatisfied.into_iter().next() {
        Some(child) => Err(GateError::UnsummarizedChild {
            parent: node.clone(),
            child: child.clone(),
        }),
        None => Ok(()),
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
    fn no_children_is_trivially_complete() {
        let parent = id("leaf");
        assert!(containment_complete(&parent, &[], &HashMap::new(), &HashSet::new()).is_ok());
    }

    #[test]
    fn rejects_while_any_child_is_unsummarized() {
        let parent = id("parent");
        let a = id("a");
        let b = id("b");
        let children = [a.clone(), b.clone()];

        let mut summaries: HashMap<NodeId, &str> = HashMap::new();
        summaries.insert(a.clone(), "summary of a");
        // `b` has no summary and is not ineligible: gate must reject.

        let err = containment_complete(&parent, &children, &summaries, &HashSet::new())
            .expect_err("expected rejection while b is unsummarized");
        assert_eq!(
            err,
            GateError::UnsummarizedChild {
                parent: parent.clone(),
                child: b,
            }
        );
    }

    #[test]
    fn accepts_once_every_child_is_filled() {
        let parent = id("parent");
        let a = id("a");
        let b = id("b");
        let children = [a.clone(), b.clone()];

        let mut summaries: HashMap<NodeId, &str> = HashMap::new();
        summaries.insert(a, "summary of a");
        summaries.insert(b, "summary of b");

        assert!(containment_complete(&parent, &children, &summaries, &HashSet::new()).is_ok());
    }

    #[test]
    fn ineligible_child_counts_as_satisfied() {
        let parent = id("parent");
        let a = id("a");
        let b = id("b"); // anonymous block, never summarized
        let children = [a.clone(), b.clone()];

        let mut summaries: HashMap<NodeId, &str> = HashMap::new();
        summaries.insert(a, "summary of a");

        let mut ineligible = HashSet::new();
        ineligible.insert(b);

        assert!(containment_complete(&parent, &children, &summaries, &ineligible).is_ok());
    }

    #[test]
    fn first_offender_is_deterministic_regardless_of_child_order() {
        let parent = id("parent");
        let a = id("a");
        let z = id("z");
        // Neither child summarized; both orderings must report `a` — the
        // lexicographically smallest NodeId — not whichever came first in
        // the slice.
        let forward = [a.clone(), z.clone()];
        let reversed = [z.clone(), a.clone()];
        let empty_summaries: HashMap<NodeId, &str> = HashMap::new();

        let err1 =
            containment_complete(&parent, &forward, &empty_summaries, &HashSet::new()).unwrap_err();
        let err2 = containment_complete(&parent, &reversed, &empty_summaries, &HashSet::new())
            .unwrap_err();

        assert_eq!(err1, err2);
        assert_eq!(err1, GateError::UnsummarizedChild { parent, child: a });
    }

    #[test]
    fn all_children_ineligible_is_complete_with_zero_summaries() {
        let parent = id("parent");
        let a = id("a");
        let b = id("b");
        let children = [a.clone(), b.clone()];

        let mut ineligible = HashSet::new();
        ineligible.insert(a);
        ineligible.insert(b);

        assert!(containment_complete(&parent, &children, &HashMap::new(), &ineligible).is_ok());
    }

    // --- S2c: tier-2 analysis-substrate integration (policy -> gate/ready) ---

    use hylla_model::{NodeCore, Scope};

    use crate::plan::EnrichmentPlan;
    use crate::policy::{Eligibility, EligibilityPolicy, fixture_policy};
    use crate::ready::EnrichState;

    fn node(seg: &str, kind: &str) -> NodeCore {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeCore {
            id: NodeIdBuilder::new(&artifact).segment(seg).build(),
            scope: Scope::Artifact(artifact),
            kind: kind.into(),
            name: seg.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        }
    }

    /// Drives the declared policy over `nodes`, returning the ids it classifies
    /// `Ineligible` — the exact set the pipeline feeds the gate/ready feed.
    fn ineligible_ids(nodes: &[NodeCore]) -> HashSet<NodeId> {
        let policy = fixture_policy();
        nodes
            .iter()
            .filter(|n| {
                matches!(
                    policy.classify(n).expect("fixture kinds are declared"),
                    Eligibility::Ineligible(_)
                )
            })
            .map(|n| n.id.clone())
            .collect()
    }

    #[test]
    fn parent_function_with_only_tier2_children_is_complete_with_zero_summaries() {
        // §1.2.4.4: a Function whose only containment children are tier-2
        // substrate sites is containment-complete with NO summaries — mirrors
        // `all_children_ineligible_is_complete_with_zero_summaries` but the
        // ineligible set is produced by the real policy over tier-2 kinds.
        let parent_node = node("fn", "code.Function");
        let children_nodes = [
            node("alloc", "code.Allocation"),
            node("lock", "code.LockAcquire"),
            node("unlock", "code.LockRelease"),
        ];
        let children: Vec<NodeId> = children_nodes.iter().map(|n| n.id.clone()).collect();
        let ineligible = ineligible_ids(&children_nodes);
        assert_eq!(ineligible.len(), 3, "all three tier-2 children ineligible");

        assert!(
            containment_complete(&parent_node.id, &children, &HashMap::new(), &ineligible).is_ok(),
            "Function with only tier-2 children must be complete with zero summaries"
        );
    }

    #[test]
    fn ready_feed_never_emits_a_tier2_node_as_a_summary_target() {
        // Pipeline classifies tier-2 substrate Ineligible -> marks it satisfied
        // (same slot as an enriched node) -> the ready feed must therefore never
        // offer it as a summarize-me unit. Parent Function depends on the
        // substrate child; once the child is marked satisfied the Function
        // becomes ready, the child never does.
        let parent_node = node("fn", "code.Function");
        let child_node = node("alloc", "code.Allocation");
        let nodes = [parent_node.clone(), child_node.clone()];
        let deps = vec![(parent_node.id.clone(), child_node.id.clone())];
        let never_summarized = ineligible_ids(&nodes);
        let plan = EnrichmentPlan::from_graph(&nodes, &deps, &never_summarized).unwrap();
        assert_eq!(
            plan.level_of(&parent_node.id),
            Some(0),
            "a substrate-only child adds no step to its parent's level"
        );

        // Mark every policy-ineligible node satisfied, exactly as the pipeline
        // does for substrate before computing the frontier.
        let mut state = EnrichState::new();
        for id in never_summarized.iter().cloned() {
            state.mark_satisfied(id);
        }

        let batch = plan.ready(&state);
        // The only ready summary target is the Function; the tier-2 child is
        // absent from every unit's node set.
        assert!(
            batch
                .units
                .iter()
                .flat_map(|u| &u.node_ids)
                .all(|n| *n != child_node.id),
            "tier-2 substrate node must never be a ready summary target"
        );
        assert_eq!(
            batch.units.len(),
            1,
            "exactly the parent Function is ready to summarize"
        );
        assert_eq!(batch.units[0].node_ids, vec![parent_node.id]);
    }
}
