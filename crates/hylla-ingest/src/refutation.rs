//! Refutation marking: a refuted node's review flag and its BUBBLE to
//! dependants along real dependency edges.
//!
//! Refutation FLAGS and
//! BUBBLES, never force-recomputes. A dependant receives a review flag and a
//! credibility reduction — never an automatic rewrite. This module raises the
//! flag and never touches `summary`. A flagged version carries the summary
//! written for an earlier version as a placeholder: the enrichment submit
//! takes exactly one new summary for it, which clears the flag.
//!
//! # Bounded by dependency, never by proximity
//! Reach is the reverse closure over [`EdgeFamily::DependsOn`] edges whose
//! `relation_kind` the CALLER declared, plus — when the caller declares it —
//! containment ANCESTORS. A node adjacent to the refuted node
//! through an undeclared verb, through an edge pointing the other way, or as a
//! SIBLING under a shared container is NOT reached. Over-reach is worse than no
//! propagation: a flag that fires on unrelated nodes stops meaning anything.
//!
//! # Credibility is CAPPED, not multiplied
//! A flagged dependant's `veracity` is clamped DOWN to the declared factor.
//! A multiply would compound on every re-run and sink an unrelated-to-this-run
//! node toward zero; a clamp is idempotent by construction and monotone. The
//! cost is that two independent refutations of the same dependant do not stack
//! — stacking needs a permanent per-refutation mark store, which does not
//! exist yet.
//!
//! An ABSENT `veracity` is clamped as if it were `1.0` because that is exactly
//! how the serving blend already reads it: `veracity_factor(None, w) ==
//! veracity_factor(Some(1.0), w)` for every weight (`hylla_search::rank`). The
//! clamp therefore asserts no new fact about an unasserted node, it only moves
//! it off the neutral position the ranker already gave it.
//!
//! # Suppression, never exclusion
//! The mark leaves the node's window OPEN. A flagged node still appears in
//! results and is demoted by RANK — OLD and REFUTED are different axes.

use futures::StreamExt;
use hylla_model::{
    ChangeSet, Edge, EdgeFamily, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use std::collections::{BTreeSet, VecDeque};

/// The seeded default credibility factor. A SEED for a
/// declaration layer to store and a caller to override — never read implicitly:
/// [`RefutationPolicy`] has no `Default`, so a call site cannot acquire this
/// value without naming it.
pub const SEED_CREDIBILITY_FACTOR: f32 = 0.5;

/// What a refutation bubble is allowed to do, declared by the caller.
///
/// No `Default` impl on purpose: a compiled constant a caller cannot
/// override is a violation even when its value is the one we want.
#[derive(Debug, Clone, PartialEq)]
pub struct RefutationPolicy {
    /// Ceiling a flagged dependant's `veracity` is clamped to, in `[0.0, 1.0]`.
    pub credibility_factor: f32,
    /// The `depends_on` verbs the bubble travels. An edge whose verb is not
    /// listed does not propagate, whatever else it connects.
    pub dependency_verbs: Vec<SmolStr>,
    /// Whether a CONTAINMENT ANCESTOR counts as a dependant: a
    /// parent's bottom-up summary is accumulated from its children, so a
    /// refuted child does make its ancestors stale. Declared, because whether a
    /// container is flagged is the caller's frontier to draw. Travels
    /// ancestors ONLY — a SIBLING under the same container is topological
    /// proximity, not dependency, and is never reached.
    pub include_containment_ancestors: bool,
    /// Hop ceiling, or `None` for the full transitive closure. A reached hop
    /// beyond the ceiling is REPORTED, never silently dropped.
    pub max_depth: Option<u32>,
}

impl RefutationPolicy {
    /// # Errors
    /// [`RefutationError::InvalidFactor`] outside `[0.0, 1.0]` or not finite;
    /// [`RefutationError::NoDependencyVerbs`] when the verb set is empty or
    /// carries an empty verb — a bubble that can reach nothing is a
    /// mis-declaration, not a no-op.
    pub fn validate(&self) -> Result<(), RefutationError> {
        if !self.credibility_factor.is_finite() || !(0.0..=1.0).contains(&self.credibility_factor) {
            return Err(RefutationError::InvalidFactor {
                value: self.credibility_factor,
            });
        }
        if self.dependency_verbs.is_empty() || self.dependency_verbs.iter().any(|v| v.is_empty()) {
            return Err(RefutationError::NoDependencyVerbs);
        }
        Ok(())
    }
}

/// What one [`mark_refuted`] run actually did. Every count is observed while
/// writing, never a placeholder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefutationMarkReport {
    /// The refuted node carried an `Enrichment` and its `review_due` was raised
    /// (or was already raised). `false` when the node has no summary to review.
    pub origin_flagged: bool,
    /// Distinct dependants reached through declared dependency edges.
    pub dependants_reached: u64,
    /// Dependants whose `review_due` this run raised from `false`.
    pub review_flags_raised: u64,
    /// Dependants whose `veracity` this run lowered.
    pub credibility_lowered: u64,
    /// Version windows closed by the write — the time-travel proof that a
    /// pre-mark `as_of` read still sees the unflagged node.
    pub windows_closed: u64,
    /// Reached dependants carrying NO enrichment: the credibility clamp still
    /// applied, but there is no summary to flag for review. Reported rather
    /// than counted as flagged (NO SILENT CAPS). Ascending, deduped.
    pub dependants_without_enrichment: Vec<String>,
    /// Dependants left UNVISITED because `max_depth` cut the walk. Non-empty
    /// means the bubble under-reached, which the caller must see. Ascending,
    /// deduped.
    pub depth_truncated: Vec<String>,
}

/// Refutation marking failures. Typed so a caller branches rather than
/// string-matching.
#[derive(Debug, thiserror::Error)]
pub enum RefutationError {
    /// `credibility_factor` outside `[0.0, 1.0]`, or not finite.
    #[error("credibility_factor must be a finite value within [0.0, 1.0], got {value}")]
    InvalidFactor {
        /// The rejected value.
        value: f32,
    },
    /// The declared verb set is empty, or carries an empty verb.
    #[error("refutation policy must declare at least one non-empty dependency verb")]
    NoDependencyVerbs,
    /// The scope's HEAD sits at the last representable band, so the mark has no
    /// forward band to land in. Fail loud rather than write backward over HEAD.
    #[error("refutation mark cannot allocate a committed band past {band}")]
    BandOverflow {
        /// The band HEAD already occupies.
        band: i64,
    },
    /// A storage read or write failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Raises the review flag on `refuted` and bubbles it to every dependant
/// reachable through the DECLARED dependency verbs, clamping each reached
/// dependant's credibility.
///
/// Never rewrites a summary, never closes a node's window, never writes the
/// refuted node's own `veracity` — the retraction sync owns that axis
/// (`crate::retraction::apply`).
///
/// The whole mark lands in ONE atomic [`Storage::apply`]: a partially bubbled
/// graph would under-report, which is the failure mode this module exists to
/// avoid.
///
/// # Errors
/// [`RefutationError::InvalidFactor`] / [`RefutationError::NoDependencyVerbs`]
/// before any read; [`RefutationError::Storage`] from the traversal or write.
pub async fn mark_refuted<S>(
    storage: &S,
    scope: &Scope,
    refuted: &NodeId,
    policy: &RefutationPolicy,
) -> Result<RefutationMarkReport, RefutationError>
where
    S: Storage + ?Sized,
{
    policy.validate()?;

    // Fail loud on a refuted node that does not exist, BEFORE any traversal.
    let mut origin = storage.get_node(scope, refuted).await?;
    let reach = walk_dependants(storage, scope, refuted, policy).await?;

    let mut report = RefutationMarkReport {
        dependants_reached: reach.dependants.len() as u64,
        depth_truncated: reach.truncated.iter().map(NodeId::to_string).collect(),
        ..Default::default()
    };

    let snapshot = next_committed_snapshot(storage, scope).await?;
    let mut writes: Vec<Node> = Vec::new();

    if let Some(enrichment) = origin.enrichment.as_mut() {
        report.origin_flagged = true;
        if !enrichment.review_due {
            enrichment.review_due = true;
            origin.version = forward_window(&origin, snapshot);
            writes.push(origin);
        }
    }

    for id in &reach.dependants {
        let mut updated = storage.get_node(scope, id).await?;
        let mut changed = false;

        match updated.enrichment.as_mut() {
            Some(enrichment) => {
                if !enrichment.review_due {
                    enrichment.review_due = true;
                    report.review_flags_raised += 1;
                    changed = true;
                }
            }
            None => report.dependants_without_enrichment.push(id.to_string()),
        }

        // Absent veracity clamps from 1.0: that is the position the serving
        // blend already reads it at, so the clamp asserts nothing new.
        let prior = updated.core.veracity.unwrap_or(1.0);
        if prior > policy.credibility_factor {
            updated.core.veracity = Some(policy.credibility_factor);
            report.credibility_lowered += 1;
            changed = true;
        }

        if changed {
            updated.version = forward_window(&updated, snapshot);
            writes.push(updated);
        }
    }

    report.dependants_without_enrichment.sort_unstable();
    report.dependants_without_enrichment.dedup();
    report.depth_truncated.sort_unstable();
    report.depth_truncated.dedup();

    if !writes.is_empty() {
        let applied = storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: writes,
                edges: Vec::new(),
            })
            .await?;
        report.windows_closed = applied.windows_closed;
    }

    Ok(report)
}

/// The reverse dependency closure of one refuted node.
struct Reach {
    /// Dependants, excluding the origin. Deterministic order.
    dependants: Vec<NodeId>,
    /// Nodes a `max_depth` ceiling stopped the walk at.
    truncated: Vec<NodeId>,
}

/// Reverse-BFS: `X` is a dependant of `Y` when an edge `X -> Y` carries a
/// declared dependency verb, so incoming edges (`to = Y`) are what the walk
/// follows. A `contains` edge is the wrong family and never travels; an
/// undeclared verb never travels.
async fn walk_dependants<S>(
    storage: &S,
    scope: &Scope,
    refuted: &NodeId,
    policy: &RefutationPolicy,
) -> Result<Reach, RefutationError>
where
    S: Storage + ?Sized,
{
    let mut seen: BTreeSet<NodeId> = BTreeSet::new();
    seen.insert(refuted.clone());
    let mut frontier: VecDeque<(NodeId, u32)> = VecDeque::new();
    frontier.push_back((refuted.clone(), 0));

    let mut dependants: Vec<NodeId> = Vec::new();
    let mut truncated: BTreeSet<NodeId> = BTreeSet::new();

    while let Some((current, depth)) = frontier.pop_front() {
        let mut incoming = storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: None,
            to: Some(current.clone()),
            snapshot: None,
            version: None,
            git: None,
        });

        while let Some(edge) = incoming.next().await {
            let edge = edge?;
            if !travels(&edge, policy) {
                continue;
            }
            if seen.contains(&edge.from) {
                continue;
            }
            let next_depth = depth + 1;
            if policy.max_depth.is_some_and(|max| next_depth > max) {
                truncated.insert(edge.from.clone());
                continue;
            }
            seen.insert(edge.from.clone());
            dependants.push(edge.from.clone());
            frontier.push_back((edge.from, next_depth));
        }
    }

    // A node reached within the ceiling is not truncated, whichever path found
    // it first.
    truncated.retain(|id| !seen.contains(id));

    Ok(Reach {
        dependants,
        truncated: truncated.into_iter().collect(),
    })
}

/// Whether the bubble crosses this edge: the dependency FAMILY plus a verb the
/// caller declared. Both halves are load-bearing — the family alone admits
/// `cites`, and a verb alone would admit nothing, since only `depends_on` rows
/// carry one.
fn travels(edge: &Edge, policy: &RefutationPolicy) -> bool {
    match edge.edge_family {
        EdgeFamily::DependsOn => edge
            .relation_kind
            .as_ref()
            .is_some_and(|verb| policy.dependency_verbs.iter().any(|d| d == verb)),
        // A `contains` edge runs parent -> child, so following it BACKWARDS from
        // the refuted node reaches its ancestors and never its siblings.
        EdgeFamily::Contains => policy.include_containment_ancestors,
        EdgeFamily::DefinesValueOf => false,
    }
}

/// The window a marked row opens at `snapshot`. The head the snapshot is
/// derived from counts every open row in scope, so it lies strictly past the
/// row read; an equal start would rewrite that version in place and lose the
/// record written for it.
fn forward_window(read: &Node, snapshot: Snapshot) -> SnapshotWindow {
    debug_assert!(
        snapshot > read.version.snapshot_start,
        "a refutation mark at {snapshot:?} must land past the version it read, {:?}",
        read.version.snapshot_start
    );
    SnapshotWindow::open(snapshot)
}

/// The next committed band, so the mark lands FORWARD of every open row in
/// scope and the pre-mark state stays readable `as_of` the old band.
async fn next_committed_snapshot<S>(storage: &S, scope: &Scope) -> Result<Snapshot, RefutationError>
where
    S: Storage + ?Sized,
{
    let head = storage.graph_head(Some(scope.clone())).await?;
    let head = Snapshot::new(head.max_snapshot);
    let band = head.band();
    head.next_committed()
        .map_err(|_| RefutationError::BandOverflow { band })
}

/// Node ids whose `review_due` is raised, for a caller that wants the frontier
/// without writing. Kept beside the writer so the two cannot disagree about
/// what a dependant is.
///
/// # Errors
/// As [`mark_refuted`]'s traversal.
pub async fn dependants_of<S>(
    storage: &S,
    scope: &Scope,
    refuted: &NodeId,
    policy: &RefutationPolicy,
) -> Result<Vec<NodeId>, RefutationError>
where
    S: Storage + ?Sized,
{
    policy.validate()?;
    Ok(walk_dependants(storage, scope, refuted, policy)
        .await?
        .dependants)
}

/// Every node in scope whose summary is due for review — the read the ready
/// feed owes. Streams rather than collecting the whole scope.
///
/// # Errors
/// [`RefutationError::Storage`] from the node stream.
pub async fn review_due_nodes<S>(storage: &S, scope: &Scope) -> Result<Vec<NodeId>, RefutationError>
where
    S: Storage + ?Sized,
{
    let mut due = Vec::new();
    let mut stream = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    while let Some(node) = stream.next().await {
        let node = node?;
        if node.enrichment.as_ref().is_some_and(|e| e.review_due) {
            due.push(node.core.id.clone());
        }
    }
    Ok(due)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::DEPENDENCY_VERBS;

    fn policy() -> RefutationPolicy {
        RefutationPolicy {
            credibility_factor: SEED_CREDIBILITY_FACTOR,
            dependency_verbs: DEPENDENCY_VERBS.iter().map(|v| SmolStr::from(*v)).collect(),
            include_containment_ancestors: false,
            max_depth: None,
        }
    }

    #[test]
    fn policy_rejects_a_factor_outside_the_unit_interval() {
        let mut p = policy();
        p.credibility_factor = 1.5;
        assert!(matches!(
            p.validate(),
            Err(RefutationError::InvalidFactor { .. })
        ));
        p.credibility_factor = -0.1;
        assert!(matches!(
            p.validate(),
            Err(RefutationError::InvalidFactor { .. })
        ));
        p.credibility_factor = f32::NAN;
        assert!(matches!(
            p.validate(),
            Err(RefutationError::InvalidFactor { .. })
        ));
    }

    #[test]
    fn policy_rejects_a_bubble_that_can_reach_nothing() {
        let mut p = policy();
        p.dependency_verbs.clear();
        assert!(matches!(
            p.validate(),
            Err(RefutationError::NoDependencyVerbs)
        ));
        p.dependency_verbs = vec![SmolStr::from("")];
        assert!(matches!(
            p.validate(),
            Err(RefutationError::NoDependencyVerbs)
        ));
    }

    #[test]
    fn policy_accepts_the_declared_seed() {
        assert!(policy().validate().is_ok());
    }
}
