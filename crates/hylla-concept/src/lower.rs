//! Lowers a compiled [`RefineIntent`] plan into ONE storage transaction.
//!
//! [`RefineOp::compile`](crate::RefineOp::compile) is pure and scope-free: a
//! `CloseExpresses` names a member and a sense, never the artifact whose edge
//! holds them. Scope lives in the LIVE rows, so lowering takes those rows and
//! returns a [`ConceptRefineWrite`] — corpus mutation plus one batch per
//! artifact scope, written together or not at all.
//!
//! TWO PLACES THE PLAN CARRIES TWO INTENTS FOR ONE ROW, and both collapse here
//! rather than reaching storage: a merged sense is `CloseConcept` + `OpenAlias`
//! at ONE id, and a retargeted alias is `CloseAlias` + `OpenAlias` at ONE id. A
//! batch carrying two rows for one identity is refused as a caller bug, so the
//! lowering emits the single row the transition actually is — a canonical
//! replaced by its alias, or an alias pointing somewhere new.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ChangeSet, Edge, Node, NodeId, Scope, Snapshot, SnapshotWindow};
use hylla_storage::ConceptRefineWrite;
use hylla_storage::traits::ConceptMutationAnchor;
use thiserror::Error;

use crate::mint::{HUMAN_CURATED_PROVENANCE, concept_sense_alias_node, sense_alias_of_edge};
use crate::{ConceptSenseId, RefineIntent};

/// The exact live rows a refine plan rewrites, as the caller read them.
///
/// Rows, not summaries: closing a window restates the row, so the lowering
/// needs the bytes it is closing rather than a fact about them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveRefineState {
    /// Every live artifact-scoped `expresses` edge over the senses in the plan.
    /// One member may appear in several artifact scopes; all of them move.
    pub memberships: Vec<Edge>,
    /// Every live corpus `concept.Concept` row the plan anchors on.
    pub concepts: Vec<Node>,
    /// Every live corpus `concept.ConceptAlias` row paired with its live
    /// `alias-of` projection edge.
    pub aliases: Vec<(Node, Edge)>,
}

/// Why a plan could not be lowered against the live rows it was compiled from.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LowerError {
    #[error("missing authoritative published position for {scope:?}")]
    MissingPosition { scope: Scope },
    #[error(transparent)]
    Temporal(#[from] hylla_model::TemporalError),
    /// The plan closes a membership no live edge holds — the caller's live read
    /// and its plan disagree.
    #[error("no live expresses edge from {member} to {sense_id}")]
    NoLiveMembership {
        /// Member endpoint the plan named.
        member: NodeId,
        /// Exact canonical endpoint the plan named.
        sense_id: ConceptSenseId,
    },
    /// The plan opens a membership for a member whose artifact scope nothing in
    /// the plan or the live rows establishes. Guessing one would write the edge
    /// into an artifact the member does not live in.
    #[error("cannot place a new expresses edge for {member}: no live scope known")]
    UnknownMemberScope {
        /// Member endpoint the plan named.
        member: NodeId,
    },
    /// The plan mutates a corpus concept with no live row.
    #[error("no live corpus concept row for {sense_id}")]
    NoLiveConcept {
        /// Exact canonical identity the plan named.
        sense_id: ConceptSenseId,
    },
    /// The plan closes an alias with no live row.
    #[error("no live corpus alias row for {alias_id}")]
    NoLiveAlias {
        /// Exact alias identity the plan named.
        alias_id: ConceptSenseId,
    },
    /// An alias row cannot target itself.
    #[error("alias {alias_id} cannot target itself")]
    SelfAlias {
        /// Exact alias identity.
        alias_id: ConceptSenseId,
    },
}

/// Lowers `plan` into ONE multi-scope write against `live`, landing every row at
/// `at`.
///
/// `gated` is the sense the refine is about — the merge target, the split
/// source, the pruned concept. It anchors the transaction the way
/// `CasExpectation::node_id` anchors a single-scope CAS.
///
/// # Errors
/// [`LowerError`] when the plan names live state `live` does not carry. Nothing
/// is written and nothing is guessed: a membership whose scope is unknown is
/// refused rather than placed in a plausible artifact.
pub fn lower(
    plan: &[RefineIntent],
    live: &LiveRefineState,
    gated: &ConceptSenseId,
    at: Snapshot,
    positions: &BTreeMap<(String, String), hylla_model::IngestPosition>,
) -> Result<ConceptRefineWrite, LowerError> {
    // Keyed by the artifact pair rather than by `Scope`, which is not `Ord`.
    let mut membership_batches = BTreeMap::<ScopeKey, (Scope, Vec<Edge>)>::new();
    let mut corpus_nodes = BTreeMap::<NodeId, Node>::new();
    let mut corpus_edges = Vec::<Edge>::new();
    let mut retirements = BTreeSet::<NodeId>::new();
    let mut anchor_senses = BTreeMap::<NodeId, ConceptSenseId>::new();
    // Where each member's live edges sit, so an `OpenExpresses` lands in the
    // same artifacts the matching `CloseExpresses` emptied.
    let mut member_scopes = BTreeMap::<NodeId, BTreeMap<ScopeKey, Scope>>::new();
    for edge in &live.memberships {
        member_scopes
            .entry(edge.from.clone())
            .or_default()
            .insert(scope_key(&edge.scope), edge.scope.clone());
    }

    anchor_senses.insert(gated.as_node_id().clone(), gated.clone());

    for intent in plan {
        match intent {
            RefineIntent::CloseExpresses { member, sense_id } => {
                let matched = live
                    .memberships
                    .iter()
                    .filter(|edge| &edge.from == member && edge.to == *sense_id.as_node_id())
                    .collect::<Vec<_>>();
                if matched.is_empty() {
                    return Err(LowerError::NoLiveMembership {
                        member: member.clone(),
                        sense_id: sense_id.clone(),
                    });
                }
                for edge in matched {
                    let mut closed = edge.clone();
                    closed.version.version_end = Some(at);
                    let position = published_position(positions, &edge.scope)?;
                    closed.axes = edge.axes.close(position, position.git.is_some())?;
                    membership_batches
                        .entry(scope_key(&edge.scope))
                        .or_insert_with(|| (edge.scope.clone(), Vec::new()))
                        .1
                        .push(closed);
                }
                anchor_senses.insert(sense_id.as_node_id().clone(), sense_id.clone());
            }
            RefineIntent::OpenExpresses { member, sense_id } => {
                let scopes =
                    member_scopes
                        .get(member)
                        .ok_or_else(|| LowerError::UnknownMemberScope {
                            member: member.clone(),
                        })?;
                for (key, scope) in scopes {
                    membership_batches
                        .entry(key.clone())
                        .or_insert_with(|| (scope.clone(), Vec::new()))
                        .1
                        .push(expresses_edge(
                            member,
                            sense_id,
                            scope,
                            at,
                            hylla_model::AxisWindows::open(published_position(positions, scope)?)?,
                        ));
                }
                anchor_senses.insert(sense_id.as_node_id().clone(), sense_id.clone());
            }
            RefineIntent::CloseConcept { sense_id } => {
                let live_row = live
                    .concepts
                    .iter()
                    .find(|node| node.core.id == *sense_id.as_node_id())
                    .ok_or_else(|| LowerError::NoLiveConcept {
                        sense_id: sense_id.clone(),
                    })?;
                retirements.insert(sense_id.as_node_id().clone());
                anchor_senses.insert(sense_id.as_node_id().clone(), sense_id.clone());
                // A later `OpenAlias` at this id overwrites this row: a merged
                // sense is REPLACED by its alias, never closed and reopened.
                let mut closed = live_row.clone();
                closed.version.version_end = Some(at);
                let position = published_position(positions, &Scope::Corpus)?;
                closed.axes = live_row.axes.close(position, position.git.is_some())?;
                corpus_nodes
                    .entry(sense_id.as_node_id().clone())
                    .or_insert(closed);
            }
            RefineIntent::CloseAlias {
                alias_id,
                canonical_id,
            } => {
                let (_, live_edge) = live
                    .aliases
                    .iter()
                    .find(|(node, _)| node.core.id == *alias_id.as_node_id())
                    .ok_or_else(|| LowerError::NoLiveAlias {
                        alias_id: alias_id.clone(),
                    })?;
                let mut closed = live_edge.clone();
                closed.version.version_end = Some(at);
                let position = published_position(positions, &Scope::Corpus)?;
                closed.axes = live_edge.axes.close(position, position.git.is_some())?;
                corpus_edges.push(closed);
                anchor_senses.insert(canonical_id.as_node_id().clone(), canonical_id.clone());
            }
            RefineIntent::OpenAlias {
                label,
                canonical_id,
            } => {
                let mut node = concept_sense_alias_node(
                    label,
                    canonical_id,
                    hylla_model::AxisWindows::open(published_position(positions, &Scope::Corpus)?)?,
                )
                .map_err(|_| LowerError::SelfAlias {
                    alias_id: label.sense_id().clone(),
                })?;
                node.version = SnapshotWindow::open(at);
                // Replaces a `CloseConcept` row at this id when the plan carries
                // both — one identity, one row.
                corpus_nodes.insert(label.sense_id().as_node_id().clone(), node);
                anchor_senses.insert(canonical_id.as_node_id().clone(), canonical_id.clone());
            }
            RefineIntent::OpenAliasEdge {
                alias_id,
                canonical_id,
            } => {
                let mut edge = sense_alias_of_edge(
                    alias_id,
                    canonical_id,
                    hylla_model::AxisWindows::open(published_position(positions, &Scope::Corpus)?)?,
                )
                .map_err(|_| LowerError::SelfAlias {
                    alias_id: alias_id.clone(),
                })?;
                edge.version = SnapshotWindow::open(at);
                corpus_edges.push(edge);
                anchor_senses.insert(canonical_id.as_node_id().clone(), canonical_id.clone());
            }
        }
    }

    // An alias identity is never an anchored CONCEPT: the substrate anchors
    // exact canonical senses, and an alias is what a retired one becomes.
    let alias_ids = live
        .aliases
        .iter()
        .map(|(node, _)| node.core.id.clone())
        .collect::<BTreeSet<_>>();
    let mut anchors = BTreeMap::new();
    for (id, sense_id) in anchor_senses {
        if alias_ids.contains(&id) && !retirements.contains(&id) {
            continue;
        }
        let live_row = live
            .concepts
            .iter()
            .find(|node| node.core.id == id)
            .ok_or(LowerError::NoLiveConcept { sense_id })?;
        anchors.insert(
            id.clone(),
            ConceptMutationAnchor {
                expected_version_start: live_row.version.version_start,
                expected_aliases: live
                    .aliases
                    .iter()
                    .filter(|(_, edge)| edge.to == id)
                    .map(|(node, _)| node.core.id.clone())
                    .collect(),
            },
        );
    }

    let corpus = if !corpus_nodes.is_empty() || !corpus_edges.is_empty() {
        Some(ChangeSet {
            position: published_position(positions, &Scope::Corpus)?,
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: corpus_nodes.into_values().collect(),
            edges: corpus_edges,
        })
    } else {
        None
    };

    Ok(ConceptRefineWrite {
        corpus,
        memberships: membership_batches
            .into_values()
            .map(|(scope, edges)| {
                Ok(ChangeSet {
                    position: published_position(positions, &scope)?,
                    scope,
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges,
                })
            })
            .collect::<Result<Vec<_>, LowerError>>()?,
        anchors,
        retirements,
        gated: gated.as_node_id().clone(),
    })
}

/// `(artifact_id, branch)`, or `("", "")` for the corpus — [`Scope`] is not
/// `Ord`, and a lowering needs a deterministic key to group batches by.
type ScopeKey = (String, String);

fn scope_key(scope: &Scope) -> ScopeKey {
    match scope {
        Scope::Artifact(artifact) => (
            artifact.artifact_id.to_string(),
            artifact.branch.to_string(),
        ),
        Scope::Corpus => (String::new(), String::new()),
    }
}

/// One artifact-scoped `expresses` edge, opened at the refine's snapshot.
fn published_position(
    positions: &BTreeMap<(String, String), hylla_model::IngestPosition>,
    scope: &Scope,
) -> Result<hylla_model::IngestPosition, LowerError> {
    positions
        .get(&scope_key(scope))
        .copied()
        .ok_or_else(|| LowerError::MissingPosition {
            scope: scope.clone(),
        })
}

fn expresses_edge(
    member: &NodeId,
    sense_id: &ConceptSenseId,
    scope: &Scope,
    at: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Edge {
    Edge {
        from: member.clone(),
        to: sense_id.as_node_id().clone(),
        edge_family: hylla_model::EdgeFamily::DependsOn,
        relation_kind: Some(smol_str::SmolStr::from("expresses")),
        scope: scope.clone(),
        algo_provenance: smol_str::SmolStr::from(HUMAN_CURATED_PROVENANCE),
        confidence: 1.0,
        confidence_tier: hylla_model::ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes,
        version: SnapshotWindow::open(at),
    }
}

/// Every refusal `lower` can raise, watched firing.
///
/// A plan compiled against one live read and lowered against another is the
/// state these arms exist for. Lowering it anyway would write an `expresses`
/// edge into a plausible artifact, or anchor a transaction on a concept row
/// that is not there — both silent, both corrupting.
#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder};

    use super::*;

    mod positions {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/positions/mod.rs"
        ));
    }

    const LIVE: Snapshot = Snapshot(Snapshot::SCALE);
    const AT: Snapshot = Snapshot(2 * Snapshot::SCALE);

    fn sense(n: u64) -> ConceptSenseId {
        ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str(&format!("00000000-0000-4000-8000-{n:012x}")).unwrap(),
        )
        .unwrap()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/one", "main").unwrap()
    }

    fn member() -> NodeId {
        NodeIdBuilder::new(&artifact()).segment("m").build()
    }

    fn concept_node(sense_id: &ConceptSenseId) -> Node {
        Node {
            core: NodeCore {
                id: sense_id.as_node_id().clone(),
                scope: Scope::Corpus,
                kind: smol_str::SmolStr::from("concept.Concept"),
                name: smol_str::SmolStr::from("alpha"),
                ..Default::default()
            },
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(LIVE),
            enrichment: None,
        }
    }

    /// The plan closes a membership the live read does not hold: the two
    /// disagree, and closing nothing while reporting a landed refine is the
    /// silent outcome this refuses.
    #[test]
    fn closing_a_membership_no_live_edge_holds_is_refused() {
        let sense_id = sense(1);
        let plan = vec![RefineIntent::CloseExpresses {
            member: member(),
            sense_id: sense_id.clone(),
        }];
        let live = LiveRefineState {
            concepts: vec![concept_node(&sense_id)],
            ..Default::default()
        };

        assert_eq!(
            lower(
                &plan,
                &live,
                &sense_id,
                AT,
                &positions::refine([&artifact()])
            ),
            Err(LowerError::NoLiveMembership {
                member: member(),
                sense_id,
            })
        );
    }

    /// Nothing says which artifact a new membership belongs in. Guessing one
    /// writes the edge into an artifact the member does not live in.
    #[test]
    fn opening_a_membership_with_no_known_scope_is_refused() {
        let sense_id = sense(1);
        let plan = vec![RefineIntent::OpenExpresses {
            member: member(),
            sense_id: sense_id.clone(),
        }];
        let live = LiveRefineState {
            concepts: vec![concept_node(&sense_id)],
            ..Default::default()
        };

        assert_eq!(
            lower(
                &plan,
                &live,
                &sense_id,
                AT,
                &positions::refine([&artifact()])
            ),
            Err(LowerError::UnknownMemberScope { member: member() })
        );
    }

    /// Closing a window restates the row, so a close with no live row to restate
    /// has nothing to write.
    #[test]
    fn mutating_a_concept_with_no_live_row_is_refused() {
        let sense_id = sense(1);
        let plan = vec![RefineIntent::CloseConcept {
            sense_id: sense_id.clone(),
        }];

        assert_eq!(
            lower(
                &plan,
                &LiveRefineState::default(),
                &sense_id,
                AT,
                &positions::refine([&artifact()])
            ),
            Err(LowerError::NoLiveConcept {
                sense_id: sense_id.clone()
            })
        );
    }

    /// The same refusal from the ANCHOR pass rather than an intent: a gated
    /// sense with no live row cannot supply the lineage the CAS gate compares
    /// against, and an unanchored transaction is an ungated one.
    #[test]
    fn a_gated_sense_with_no_live_row_is_refused() {
        let gated = sense(9);

        assert_eq!(
            lower(
                &[],
                &LiveRefineState::default(),
                &gated,
                AT,
                &positions::refine([&artifact()])
            ),
            Err(LowerError::NoLiveConcept {
                sense_id: gated.clone()
            })
        );
    }

    /// An alias close restates the live projection edge, so there must be one.
    #[test]
    fn closing_an_alias_with_no_live_row_is_refused() {
        let alias_id = sense(1);
        let canonical_id = sense(2);
        let plan = vec![RefineIntent::CloseAlias {
            alias_id: alias_id.clone(),
            canonical_id: canonical_id.clone(),
        }];
        let live = LiveRefineState {
            concepts: vec![concept_node(&canonical_id)],
            ..Default::default()
        };

        assert_eq!(
            lower(
                &plan,
                &live,
                &canonical_id,
                AT,
                &positions::refine([&artifact()])
            ),
            Err(LowerError::NoLiveAlias { alias_id })
        );
    }

    /// An alias row pointing at itself is a cycle of one: resolving the sense
    /// would never reach a canonical concept.
    #[test]
    fn an_alias_edge_targeting_itself_is_refused() {
        let id = sense(1);
        let plan = vec![RefineIntent::OpenAliasEdge {
            alias_id: id.clone(),
            canonical_id: id.clone(),
        }];
        let live = LiveRefineState {
            concepts: vec![concept_node(&id)],
            ..Default::default()
        };

        assert_eq!(
            lower(&plan, &live, &id, AT, &positions::refine([&artifact()])),
            Err(LowerError::SelfAlias {
                alias_id: id.clone()
            })
        );
    }
}
