//! Store-backed concept refinement: reads the live rows a refine names,
//! compiles the pure plan against them, lowers it, and commits the result as
//! ONE multi-scope transaction. Partial per-scope lowering is
//! forbidden, so nothing here writes a scope on its own.
//!
//! The whole registry is read, because a compiled plan must be checked
//! against every live membership and alias of the senses it touches, and a
//! refine that saw only part of them would write a plan the rest contradicts.

use std::collections::{BTreeMap, BTreeSet};

use futures::TryStreamExt;
use hylla_model::{
    ChangeSet, Edge, EdgeFamily, EdgeQuery, Node, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::lower::{LiveRefineState, LowerError, lower};
use crate::refine::{RefineContext, RefineError, RefineIntent, RefineOp};
use crate::sense::{ConceptAliasRef, ConceptAliasRefError};
use crate::{ConceptSenseId, ConceptSenseIdError, ConceptSenseRef, ConceptSenseRefError};

const CONCEPT_KIND: &str = "concept.Concept";
const ALIAS_KIND: &str = "concept.ConceptAlias";
const ALIAS_OF: &str = "alias-of";
const EXPRESSES: &str = "expresses";

/// Errors from [`refine_concepts`].
#[derive(Debug, Error)]
pub enum RefineConceptsError {
    /// A storage read failed, or the one refine transaction was refused.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// A live concept row failed exact-sense validation.
    #[error(transparent)]
    SenseRef(#[from] ConceptSenseRefError),
    /// A live alias row failed validation.
    #[error(transparent)]
    AliasRef(#[from] ConceptAliasRefError),
    /// A stored id is not a concept-sense id.
    #[error(transparent)]
    SenseId(#[from] ConceptSenseIdError),
    /// A live alias has no single live `alias-of` edge to a live canonical
    /// sense, so it cannot be validated.
    #[error("concept alias {alias_id} has {edges} live alias-of edges to live canonical senses")]
    AliasProjection {
        /// The alias row.
        alias_id: ConceptSenseId,
        /// How many qualifying edges it has.
        edges: usize,
    },
    /// The live registry is inconsistent, or the refine is invalid against it.
    #[error(transparent)]
    Refine(#[from] RefineError),
    /// The compiled plan could not be lowered against the live rows.
    #[error(transparent)]
    Lower(#[from] LowerError),
    /// A refine must land on a committed band; a working-looking one is
    /// residue a later sweep would destroy.
    #[error("refine snapshot {at:?} is not a committed band")]
    UncommittedBand {
        /// The snapshot given.
        at: Snapshot,
    },
}

/// What one refine committed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefineOutcome {
    /// `expresses` memberships closed.
    pub memberships_closed: usize,
    /// `expresses` memberships opened.
    pub memberships_opened: usize,
    /// Canonical senses retired: merged into an alias, or pruned.
    pub senses_retired: Vec<ConceptSenseId>,
    /// Alias rows opened or repointed.
    pub aliases_opened: usize,
    /// Artifact scopes the one transaction wrote.
    pub artifact_scopes: usize,
}

/// Every live registry row a refine may name.
struct LiveRegistry {
    concepts: Vec<Node>,
    senses: Vec<ConceptSenseRef>,
    aliases: Vec<(Node, Edge)>,
    alias_refs: Vec<ConceptAliasRef>,
    memberships: Vec<Edge>,
}

async fn load(store: &dyn Storage) -> Result<LiveRegistry, RefineConceptsError> {
    let nodes: Vec<Node> = store
        .nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from(CONCEPT_KIND), SmolStr::from(ALIAS_KIND)],
            ..Default::default()
        })
        .try_collect()
        .await?;
    let (concepts, alias_nodes): (Vec<Node>, Vec<Node>) = nodes
        .into_iter()
        .partition(|node| node.core.kind.as_str() == CONCEPT_KIND);
    let senses = concepts
        .iter()
        .map(ConceptSenseRef::from_node)
        .collect::<Result<Vec<_>, _>>()?;
    let by_id: BTreeMap<&ConceptSenseId, &ConceptSenseRef> =
        senses.iter().map(|s| (s.sense_id(), s)).collect();

    let alias_edges: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from(ALIAS_OF)],
            ..Default::default()
        })
        .try_collect()
        .await?;
    let mut aliases = Vec::new();
    let mut alias_refs = Vec::new();
    for node in alias_nodes {
        let alias_id = ConceptSenseId::new(node.core.id.clone())?;
        let projections: Vec<(&Edge, &ConceptSenseRef)> = alias_edges
            .iter()
            .filter(|edge| edge.from == node.core.id)
            .filter_map(|edge| {
                let target = ConceptSenseId::new(edge.to.clone()).ok()?;
                by_id.get(&target).map(|sense| (edge, *sense))
            })
            .collect();
        let [(edge, canonical)] = projections.as_slice() else {
            return Err(RefineConceptsError::AliasProjection {
                alias_id,
                edges: projections.len(),
            });
        };
        alias_refs.push(ConceptAliasRef::from_live_parts(&node, edge, canonical)?);
        aliases.push((node.clone(), (*edge).clone()));
    }

    let memberships: Vec<Edge> = store
        .edges(EdgeQuery {
            kinds: vec![SmolStr::from(EXPRESSES)],
            ..Default::default()
        })
        .try_collect()
        .await?;
    Ok(LiveRegistry {
        concepts,
        senses,
        aliases,
        alias_refs,
        memberships,
    })
}

/// A bound endpoint can hide a stored-open projection from the live registry.
/// Its close needs the old target's anchor, but the hidden projection is not
/// part of that target's expected visible alias inventory.
async fn complete_projection_closes(
    store: &dyn Storage,
    corpus: &mut ChangeSet,
    anchors: &mut BTreeMap<hylla_model::NodeId, hylla_storage::traits::ConceptMutationAnchor>,
    state: &LiveRefineState,
    at: Snapshot,
) -> Result<(), StorageError> {
    let mut closes = BTreeMap::<_, BTreeSet<_>>::new();
    for edge in &corpus.edges {
        if edge.version.is_closed() && edge.relation_kind.as_deref() == Some(ALIAS_OF) {
            closes
                .entry(edge.from.clone())
                .or_default()
                .insert((edge.to.clone(), edge.version.snapshot_start));
        }
    }
    for (source, mut planned) in closes {
        let mut history = store.edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from(ALIAS_OF)],
            from: Some(source),
            snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..Default::default()
        });
        while let Some(mut edge) = history.try_next().await? {
            if edge.edge_family == EdgeFamily::DependsOn
                && edge.version.is_open()
                && planned.insert((edge.to.clone(), edge.version.snapshot_start))
            {
                if !anchors.contains_key(&edge.to)
                    && let Some(target) = state.concepts.iter().find(|n| n.core.id == edge.to)
                {
                    anchors.insert(
                        edge.to.clone(),
                        hylla_storage::traits::ConceptMutationAnchor {
                            expected_snapshot_start: target.version.snapshot_start,
                            expected_aliases: state
                                .aliases
                                .iter()
                                .filter(|(_, e)| e.to == edge.to)
                                .map(|(n, _)| n.core.id.clone())
                                .collect(),
                        },
                    );
                }
                edge.version.snapshot_end = Some(at);
                corpus.edges.push(edge);
            }
        }
    }
    Ok(())
}

/// The canonical sense a refine is about, which anchors its transaction.
fn gated(op: &RefineOp) -> &ConceptSenseId {
    match op {
        RefineOp::Merge { to, .. } => to,
        RefineOp::Split { source, .. } => source,
        RefineOp::Repoint { from, .. } => from,
        RefineOp::Prune { sense_id } => sense_id,
    }
}

/// Reads the live registry, compiles `op` against it, lowers the plan at `at`,
/// and commits it as one transaction across the corpus and every artifact
/// scope it touches. A failure anywhere writes nothing.
///
/// `at` must be a committed band strictly after every row the refine closes;
/// storage refuses a window that would close at or before it opened.
///
/// # Errors
/// [`RefineConceptsError::UncommittedBand`] before any read; a corrupt live
/// row; [`RefineConceptsError::Refine`] for a refine the live state refuses
/// (unknown or aliased sense, a pruned sense with members, …);
/// [`RefineConceptsError::Lower`]; the storage refusal of the transaction.
pub async fn refine_concepts(
    store: &dyn Storage,
    op: &RefineOp,
    at: Snapshot,
) -> Result<RefineOutcome, RefineConceptsError> {
    if at.is_working() {
        return Err(RefineConceptsError::UncommittedBand { at });
    }
    let live = load(store).await?;
    let memberships = live
        .memberships
        .iter()
        .filter_map(|edge| {
            ConceptSenseId::new(edge.to.clone())
                .ok()
                .map(|sense| (edge.from.clone(), sense))
        })
        .collect();
    let ctx = RefineContext::new(live.senses.clone(), memberships, live.alias_refs.clone())?;
    let plan = op.compile(&ctx)?;

    let state = LiveRefineState {
        memberships: live.memberships,
        concepts: live.concepts,
        aliases: live.aliases,
    };
    let mut write = lower(&plan, &state, gated(op), at)?;
    if let Some(corpus) = &mut write.corpus {
        complete_projection_closes(store, corpus, &mut write.anchors, &state, at).await?;
    }
    let artifact_scopes = write.memberships.len();
    let senses_retired = write
        .retirements
        .iter()
        .map(|id| ConceptSenseId::new(id.clone()))
        .collect::<Result<Vec<_>, _>>()?;
    store.apply_concept_refine(write).await?;

    let mut outcome = RefineOutcome {
        senses_retired,
        artifact_scopes,
        ..RefineOutcome::default()
    };
    let mut aliases = BTreeSet::new();
    for intent in &plan {
        match intent {
            RefineIntent::CloseExpresses { .. } => outcome.memberships_closed += 1,
            RefineIntent::OpenExpresses { .. } => outcome.memberships_opened += 1,
            RefineIntent::OpenAlias { label, .. } => {
                aliases.insert(label.sense_id().clone());
            }
            RefineIntent::CloseConcept { .. }
            | RefineIntent::CloseAlias { .. }
            | RefineIntent::OpenAliasEdge { .. } => {}
        }
    }
    outcome.aliases_opened = aliases.len();
    Ok(outcome)
}
