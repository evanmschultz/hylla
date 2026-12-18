//! Store-backed `hylla_submit_concepts`: converts caller-submitted concept
//! candidates into exact concept-sense writes: grandfathered Auto ids, selected
//! live ids, or caller-stable opaque New ids, plus artifact-scoped `expresses`
//! edges from the submitting artifact's live nodes to the canonical sense.
//!
//! This is the storage-backed half `hylla-concept`'s crate doc promises on
//! top of the pure [`crate::mint`]/[`crate::candidate`] primitives: those
//! modules decide WHAT to do (create vs. converge), this module does the
//! actual `Storage::get_node`/`Storage::apply_cas` IO.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use futures::TryStreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, NodeId, NodeIdBuilder,
    Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::traits::{ConceptMint, ConceptMutationAnchor, InitializeContentExpected};
use hylla_storage::{CasExpectation, CasIntent, Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::candidate::ConceptCandidate;
use crate::handlers::resolve::{
    ResolveSenseError, ResolveSlugResult, has_physical_history, resolve_exact, resolve_slug,
};
use crate::mint::{HUMAN_CURATED_PROVENANCE, MintDecision, MintError, concept_sense_node, upsert};
use crate::slug::ConceptSlug;
use crate::{
    AmbiguousConceptSenses, Concept, ConceptSenseId, ConceptSenseIdError, ConceptSenseRef,
    ConceptSenseRefError, SenseSelection,
};

/// The default corpus-scope version for fresh concept nodes — COMMITTED band 1
/// (`1 * SCALE`), the band-encoded equivalent of the old raw `version 1`.
///
/// The "fixed CorpusVersion" trick (an equal-version upsert is never a
/// forward-only rewind; subtle and load-bearing): a normal fresh `Missing` initialization
/// uses this fixed lineage, and later grounded submissions converge without a
/// node write. A legacy `Blank` heal is the exception: it preserves the exact
/// open `snapshot_start` observed by the caller, so healing a later lineage is
/// an in-place update rather than a backward write or history remint.
///
/// **Committed-band, never a raw band-0 value.** The old
/// `Snapshot(1)` was WORKING-looking (`1 % SCALE != 0`, `is_working() == true`),
/// so a GDD-edit / reconcile residue sweep could destroy this co-written concept
/// node as stranded working state. `Snapshot::SCALE` is committed-by-construction
/// (`SCALE % SCALE == 0`, `is_working() == false`). A raw committed literal (NOT
/// `Snapshot::committed(1)`) because a `const` needs a compile-time value and the
/// band is FIXED — `committed()`'s runtime fail-loud arms (negative/overflow) are
/// structurally unreachable for a constant band, so a fallible call here would
/// add only a dead, untestable error branch.
///
/// `pub(crate)` so the E6 extract-done marker
/// ([`mod@crate::handlers::extract_ready`]) writes its per-artifact marker node at
/// the SAME committed band — single-sourcing the BC1 band across every plain
/// corpus-scope node this crate freshly mints, so a marker can never drift onto
/// a working-looking band a GDD/reconcile sweep would destroy.
pub(crate) const CONCEPT_VERSION: Snapshot = Snapshot(Snapshot::SCALE);

/// The identity namespace concept-node ids are built under — MOVED to
/// `hylla-model` (`scope.rs`) in D2 so [`hylla_model::NodeCore::validate`](hylla_model::Validate::validate)'s AF8
/// id↔scope coherence check and this constructor share ONE definition (the
/// validator must agree with the constructor). Re-exported here so every
/// existing `hylla_concept::handlers::corpus_concept_namespace` call site
/// (`hylla-search` concept-group fixtures, `hylla-mcp` analytics fixtures) keeps
/// compiling unchanged. U2 single-source is PRESERVED and strengthened: the
/// pairing now lives in the leaf crate the whole workspace already depends on.
pub use hylla_model::corpus_concept_namespace;

/// Builds the deterministic grandfathered Auto identity for a concept slug.
/// Additional same-name senses use caller-stable opaque ids.
pub fn concept_node_id(slug: &ConceptSlug) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(slug.as_str())
        .build()
}

/// One caller-submitted concept proposal: the [`ConceptCandidate`] shape
/// plus the node ids (in the submitting artifact) that express it.
#[derive(Debug, Clone)]
pub struct SubmitConceptRequest {
    /// Display name this candidate was extracted under (drives slug
    /// derivation via [`ConceptCandidate::slug`]).
    pub name: SmolStr,
    /// The grounded summary — required, see [`crate::candidate::gate`].
    pub summary: SmolStr,
    /// The domain this candidate was extracted from.
    pub domain: SmolStr,
    /// Node ids, within the submitting artifact, that express this concept.
    pub node_ids: Vec<NodeId>,
}

/// One submission proposal with explicit concept-sense selection intent.
#[derive(Debug, Clone)]
pub struct SelectedSubmitConceptRequest {
    /// Display name from which the immutable candidate slug is derived.
    pub name: SmolStr,
    /// Required grounded summary.
    pub summary: SmolStr,
    /// Extraction domain.
    pub domain: SmolStr,
    /// Artifact nodes that express this concept.
    pub node_ids: Vec<NodeId>,
    /// Whether to auto-resolve, select an exact live sense, or mint a
    /// caller-stable new opaque sense.
    pub selection: SenseSelection,
}

impl From<SubmitConceptRequest> for SelectedSubmitConceptRequest {
    fn from(request: SubmitConceptRequest) -> Self {
        Self {
            name: request.name,
            summary: request.summary,
            domain: request.domain,
            node_ids: request.node_ids,
            selection: SenseSelection::Auto,
        }
    }
}

/// Per-concept result of [`submit_concepts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitConceptOutcome {
    /// The concept's stable identity.
    pub slug: ConceptSlug,
    /// The authoritative canonical exact sense identity.
    pub sense_id: ConceptSenseId,
    /// `true` if this submission minted a brand-new physical concept node;
    /// `false` if it converged onto an already-existing one.
    pub created: bool,
    /// How many `expresses` edges this submission wrote.
    pub expresses_written: u64,
}

/// Errors from [`submit_concepts`].
#[derive(Debug, Error)]
pub enum SubmitConceptsError {
    /// A candidate failed the pure mint/gate decision (see
    /// [`crate::mint::upsert`]).
    #[error(transparent)]
    Mint(#[from] MintError),
    /// Exact identity construction failed.
    #[error(transparent)]
    SenseId(#[from] ConceptSenseIdError),
    /// A persisted live concept failed exact sense validation.
    #[error(transparent)]
    SenseRef(#[from] ConceptSenseRefError),
    /// Storage-backed sense resolution failed.
    #[error(transparent)]
    Resolve(#[from] ResolveSenseError),
    /// Auto selection found multiple live canonical senses.
    #[error("concept slug {slug} is ambiguous across multiple exact senses")]
    Ambiguous {
        /// Candidate slug.
        slug: ConceptSlug,
        /// Complete deterministic candidate set.
        candidates: AmbiguousConceptSenses,
    },
    /// Auto selection found retired grandfathered history and must not reopen it.
    #[error("concept slug {slug} has retired exact sense {sense_id}")]
    Retired {
        /// Candidate slug.
        slug: ConceptSlug,
        /// Retired legacy exact identity.
        sense_id: ConceptSenseId,
    },
    /// An explicit exact selection is not included by the candidate slug.
    #[error(
        "candidate slug {slug} does not resolve to requested exact sense {requested} \
         (canonical {canonical})"
    )]
    ExactSlugMismatch {
        /// Candidate slug.
        slug: ConceptSlug,
        /// Caller-requested exact identity, possibly an alias.
        requested: ConceptSenseId,
        /// Canonical identity reached from `requested`.
        canonical: ConceptSenseId,
    },
    /// A stable mint key was retried under a different slug.
    #[error(
        "opaque sense id {sense_id} already resolves to canonical {canonical}, \
         which candidate slug {slug} does not include"
    )]
    MintKeySlugMismatch {
        /// Opaque identity derived from the caller's stable key.
        sense_id: ConceptSenseId,
        /// Existing canonical identity, possibly reached through an alias.
        canonical: ConceptSenseId,
        /// Conflicting candidate slug.
        slug: ConceptSlug,
    },
    /// A selected canonical row changed identity or immutable name during
    /// submission preflight.
    #[error("selected exact sense {sense_id} has persisted slug {persisted}, expected {expected}")]
    SelectedNodeMismatch {
        /// Selected canonical identity.
        sense_id: ConceptSenseId,
        /// Persisted immutable name.
        persisted: ConceptSlug,
        /// Name expected by the selection plan.
        expected: ConceptSlug,
    },
    /// Two requests attempted to use one exact id with incompatible names.
    #[error(
        "batch plans exact sense {sense_id} under incompatible slugs {first_slug} and {second_slug}"
    )]
    BatchSenseSlugConflict {
        /// Duplicated exact identity.
        sense_id: ConceptSenseId,
        /// First planned immutable name.
        first_slug: ConceptSlug,
        /// Conflicting later immutable name.
        second_slug: ConceptSlug,
    },
    /// A caller-stable opaque id has closed history and cannot be reopened.
    #[error("opaque sense id {sense_id} for slug {slug} has retired physical history")]
    RetiredMintKey {
        /// Retired opaque exact identity.
        sense_id: ConceptSenseId,
        /// Candidate slug.
        slug: ConceptSlug,
    },
    /// An `expresses` source must be live in the submitting artifact.
    #[error("source node {node_id} is not live in submitting artifact {artifact}")]
    InvalidSourceNode {
        /// Missing or foreign caller-supplied source identity.
        node_id: NodeId,
        /// Artifact under which the source must be live.
        artifact: ArtifactRef,
    },
    /// A storage read or write failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Backward-compatible Auto submission: resolves or initializes the
/// grandfathered exact identity and writes artifact-scoped `expresses` edges
/// from live `node_ids` to the selected canonical sense.
///
/// A missing/blank concept node is initialized through one corpus-scope
/// `Storage::apply_cas`; `expresses` edges use a separate artifact-scope
/// `ConceptMutation` CAS because a single [`ChangeSet`] never mixes scopes.
///
/// # Errors
/// - [`SubmitConceptsError::Mint`] if a candidate fails
///   [`crate::candidate::gate`].
/// - [`SubmitConceptsError::Storage`] on a read/write failure.
pub async fn submit_concepts(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    edge_version: Snapshot,
    requests: Vec<SubmitConceptRequest>,
) -> Result<Vec<SubmitConceptOutcome>, SubmitConceptsError> {
    submit_selected_concepts(
        store,
        artifact,
        edge_version,
        requests.into_iter().map(Into::into).collect(),
    )
    .await
}

/// Submits a batch with explicit sense-selection intent.
///
/// Every candidate gate and every storage-backed selection is completed before
/// the first mutation. Therefore a later ambiguity, retired legacy id, or
/// selection mismatch cannot leave writes from an earlier batch item.
pub async fn submit_selected_concepts(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    edge_version: Snapshot,
    requests: Vec<SelectedSubmitConceptRequest>,
) -> Result<Vec<SubmitConceptOutcome>, SubmitConceptsError> {
    submit_visible_concepts(store, artifact, edge_version, requests, &|_| true).await
}

/// [`submit_selected_concepts`] for a caller that may see only the kinds
/// `visible` admits. A source of another kind gets the refusal a missing
/// source gets, at the same point of the checks, so the reply never tells a
/// hidden node from a missing one.
///
/// # Errors
/// As [`submit_selected_concepts`].
pub(crate) async fn submit_visible_concepts(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    edge_version: Snapshot,
    requests: Vec<SelectedSubmitConceptRequest>,
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Vec<SubmitConceptOutcome>, SubmitConceptsError> {
    let gated = requests
        .into_iter()
        .map(gate_request)
        .collect::<Result<Vec<_>, _>>()?;
    let mut plans = Vec::with_capacity(gated.len());
    for request in gated {
        plans.push(plan_request(store, request).await?);
    }
    reconcile_batch_plans(&plans)?;
    preflight_sources(store, artifact, edge_version, &plans, visible).await?;

    let mut outcomes = Vec::with_capacity(plans.len());
    for plan in plans {
        outcomes.push(execute_plan(store, artifact, edge_version, plan).await?);
    }
    Ok(outcomes)
}

struct GatedRequest {
    concept: Concept,
    node_ids: Vec<NodeId>,
    selection: SenseSelection,
}

struct SubmissionPlan {
    outcome_slug: ConceptSlug,
    sense_id: ConceptSenseId,
    node_slug: ConceptSlug,
    summary: SmolStr,
    domain: SmolStr,
    node_ids: Vec<NodeId>,
    before: Option<ExistingConcept>,
}

fn gate_request(
    request: SelectedSubmitConceptRequest,
) -> Result<GatedRequest, SubmitConceptsError> {
    let candidate = ConceptCandidate {
        name: request.name,
        summary: request.summary,
        domain: request.domain,
    };
    let concept = match upsert(None, candidate)? {
        MintDecision::Created(concept) => concept,
        MintDecision::Expressed { .. } => unreachable!("no existing concept was supplied"),
    };
    Ok(GatedRequest {
        concept,
        node_ids: request.node_ids,
        selection: request.selection,
    })
}

async fn plan_request(
    store: &dyn Storage,
    request: GatedRequest,
) -> Result<SubmissionPlan, SubmitConceptsError> {
    let outcome_slug = request.concept.slug.clone();
    let (sense_id, expected_node_slug) = match request.selection {
        SenseSelection::Auto => match resolve_slug(store, &outcome_slug).await? {
            ResolveSlugResult::Missing { legacy_id, .. } => (legacy_id, outcome_slug.clone()),
            ResolveSlugResult::Unique(candidate) => (candidate.sense_id, candidate.slug),
            ResolveSlugResult::Ambiguous(candidates) => {
                return Err(SubmitConceptsError::Ambiguous {
                    slug: outcome_slug,
                    candidates,
                });
            }
            ResolveSlugResult::Retired { sense_id, .. } => {
                return Err(SubmitConceptsError::Retired {
                    slug: outcome_slug,
                    sense_id,
                });
            }
        },
        SenseSelection::Exact(requested) => {
            let canonical = resolve_exact(store, &requested).await?;
            if !slug_includes(store, &outcome_slug, &canonical.sense_id).await? {
                return Err(SubmitConceptsError::ExactSlugMismatch {
                    slug: outcome_slug,
                    requested,
                    canonical: canonical.sense_id,
                });
            }
            (canonical.sense_id, canonical.slug)
        }
        SenseSelection::New(mint_key) => {
            let opaque_id = ConceptSenseId::from_mint_key(mint_key.into_uuid())?;
            match resolve_exact(store, &opaque_id).await {
                Ok(canonical) => {
                    if !source_name_matches(store, &opaque_id, &outcome_slug).await?
                        || !slug_includes(store, &outcome_slug, &canonical.sense_id).await?
                    {
                        return Err(SubmitConceptsError::MintKeySlugMismatch {
                            sense_id: opaque_id,
                            canonical: canonical.sense_id,
                            slug: outcome_slug,
                        });
                    }
                    (canonical.sense_id, canonical.slug)
                }
                Err(ResolveSenseError::ExactNotLive { .. }) => {
                    if has_physical_history(store, opaque_id.as_node_id()).await? {
                        return Err(SubmitConceptsError::RetiredMintKey {
                            sense_id: opaque_id,
                            slug: outcome_slug,
                        });
                    }
                    (opaque_id, outcome_slug.clone())
                }
                Err(error) => return Err(error.into()),
            }
        }
    };

    // This direct exact pre-read retains AF32 Missing/Blank CAS semantics and
    // validates persisted kind/scope/name/id from the node itself. It never
    // fabricates a Concept from caller slug data or interprets alias content as
    // a summary.
    let before = lookup_existing(store, &sense_id).await?;
    if let Some(existing) = &before
        && existing.reference.slug() != &expected_node_slug
    {
        return Err(SubmitConceptsError::SelectedNodeMismatch {
            sense_id,
            persisted: existing.reference.slug().clone(),
            expected: expected_node_slug,
        });
    }
    let node_slug = before.as_ref().map_or(expected_node_slug, |existing| {
        existing.reference.slug().clone()
    });

    Ok(SubmissionPlan {
        outcome_slug,
        sense_id,
        node_slug,
        summary: request.concept.summary,
        domain: request.concept.domain,
        node_ids: request.node_ids,
        before,
    })
}

async fn slug_includes(
    store: &dyn Storage,
    slug: &ConceptSlug,
    canonical_id: &ConceptSenseId,
) -> Result<bool, SubmitConceptsError> {
    Ok(match resolve_slug(store, slug).await? {
        ResolveSlugResult::Unique(candidate) => candidate.sense_id == *canonical_id,
        ResolveSlugResult::Ambiguous(candidates) => candidates
            .as_slice()
            .iter()
            .any(|candidate| candidate.sense_id == *canonical_id),
        ResolveSlugResult::Missing { .. } | ResolveSlugResult::Retired { .. } => false,
    })
}

fn reconcile_batch_plans(plans: &[SubmissionPlan]) -> Result<(), SubmitConceptsError> {
    let mut slugs = HashMap::<&ConceptSenseId, &ConceptSlug>::new();
    for plan in plans {
        if let Some(first_slug) = slugs.insert(&plan.sense_id, &plan.node_slug)
            && first_slug != &plan.node_slug
        {
            return Err(SubmitConceptsError::BatchSenseSlugConflict {
                sense_id: plan.sense_id.clone(),
                first_slug: first_slug.clone(),
                second_slug: plan.node_slug.clone(),
            });
        }
    }
    Ok(())
}

async fn preflight_sources(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    edge_version: Snapshot,
    plans: &[SubmissionPlan],
    visible: &(dyn Fn(&str) -> bool + Sync),
) -> Result<(), SubmitConceptsError> {
    let mut distinct = HashSet::new();
    for source_id in plans
        .iter()
        .flat_map(|plan| plan.node_ids.iter())
        .filter(|source_id| distinct.insert((*source_id).clone()))
    {
        let required_scope = Scope::Artifact(artifact.clone());
        match store.get_node(&required_scope, source_id).await {
            Ok(node) if node.core.scope == required_scope && visible(node.core.kind.as_str()) => {
                let start = node.version.snapshot_start;
                // Legacy starts below SCALE are not GDD edits. A working source
                // binds only to a working edge in the same artifact band.
                let incompatible_working_source = start.band() > 0
                    && start.is_working()
                    && (edge_version.is_committed() || start.band() != edge_version.band());
                if start > edge_version || incompatible_working_source {
                    return Err(StorageError::CasDrift {
                        id: source_id.clone(),
                        cause: hylla_storage::CasDriftCause::StaleSnapshot,
                        detail: if incompatible_working_source {
                            "membership snapshot cannot bind the working artifact source"
                        } else {
                            "membership snapshot predates the live artifact source"
                        }
                        .into(),
                    }
                    .into());
                }
            }
            Ok(_) | Err(StorageError::NodeNotFound { .. }) => {
                return Err(SubmitConceptsError::InvalidSourceNode {
                    node_id: source_id.clone(),
                    artifact: artifact.clone(),
                });
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

async fn source_name_matches(
    store: &dyn Storage,
    source_id: &ConceptSenseId,
    slug: &ConceptSlug,
) -> Result<bool, SubmitConceptsError> {
    match store.get_node(&Scope::Corpus, source_id.as_node_id()).await {
        Ok(node) => Ok(node.core.name.as_str() == slug.as_str()),
        Err(StorageError::NodeNotFound { .. }) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

async fn execute_plan(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    edge_version: Snapshot,
    plan: SubmissionPlan,
) -> Result<SubmitConceptOutcome, SubmitConceptsError> {
    let initialize_expected = match plan.before.as_ref() {
        None => Some(InitializeContentExpected::Missing),
        Some(existing) if existing.summary.trim().is_empty() => {
            Some(InitializeContentExpected::Blank)
        }
        Some(_) => None,
    };
    let expected_snapshot_start = plan
        .before
        .as_ref()
        .map_or(CONCEPT_VERSION, |existing| existing.snapshot_start);
    let concept = Concept {
        slug: plan.node_slug.clone(),
        summary: plan.summary.clone(),
        domain: plan.domain.clone(),
    };
    let mint_node = concept_sense_node(&plan.sense_id, &concept, expected_snapshot_start);

    let edges: Vec<Edge> = plan
        .node_ids
        .iter()
        .map(|from| Edge {
            from: from.clone(),
            to: plan.sense_id.as_node_id().clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from("expresses")),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: SmolStr::from(HUMAN_CURATED_PROVENANCE),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(edge_version),
        })
        .collect();
    let expresses_written = edges.len() as u64;

    let created = if edges.is_empty() {
        write_sense_alone(
            store,
            &plan,
            initialize_expected,
            expected_snapshot_start,
            mint_node,
        )
        .await?
    } else {
        write_sense_with_membership(
            store,
            artifact,
            &plan,
            initialize_expected,
            mint_node,
            edges,
        )
        .await?
    };

    Ok(SubmitConceptOutcome {
        slug: plan.outcome_slug,
        sense_id: plan.sense_id,
        created,
        expresses_written,
    })
}

/// Initializes the corpus sense when the submission expresses no membership.
///
/// Returns whether this call physically created the row.
async fn write_sense_alone(
    store: &dyn Storage,
    plan: &SubmissionPlan,
    initialize_expected: Option<InitializeContentExpected>,
    expected_snapshot_start: Snapshot,
    mint_node: hylla_model::Node,
) -> Result<bool, SubmitConceptsError> {
    let Some(expected) = initialize_expected else {
        return Ok(false);
    };
    let write = store
        .apply_cas(
            ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![mint_node],
                edges: Vec::new(),
            },
            CasExpectation {
                node_id: plan.sense_id.as_node_id().clone(),
                expected_snapshot_start,
                intent: CasIntent::InitializeContent {
                    expected,
                    requires_open: std::collections::BTreeSet::new(),
                },
            },
        )
        .await;
    match write {
        Ok(_) => Ok(expected == InitializeContentExpected::Missing),
        Err(err @ StorageError::CasDrift { .. }) => {
            if converged_after_drift(store, &plan.sense_id, &plan.node_slug).await? {
                Ok(false)
            } else {
                Err(err.into())
            }
        }
        Err(error) => Err(error.into()),
    }
}

/// Writes the corpus sense and the artifact-scoped `expresses` membership as
/// ONE multi-scope concept transaction.
///
/// Two `apply_cas` calls cannot express this: a [`ChangeSet`] is single-scope,
/// so a membership failure after a separate mint would strand the sense — the
/// partial per-scope lowering the concept substrate forbids. The mint therefore
/// rides the [`CasIntent::ConceptMutation`] intent.
///
/// Returns whether this call physically created the row.
async fn write_sense_with_membership(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    plan: &SubmissionPlan,
    initialize_expected: Option<InitializeContentExpected>,
    mint_node: hylla_model::Node,
    edges: Vec<Edge>,
) -> Result<bool, SubmitConceptsError> {
    let membership = |anchor: ConceptMutationAnchor, mint: Option<Box<ConceptMint>>| {
        let expected_snapshot_start = anchor.expected_snapshot_start;
        CasExpectation {
            node_id: plan.sense_id.as_node_id().clone(),
            expected_snapshot_start,
            intent: CasIntent::ConceptMutation {
                anchors: BTreeMap::from([(plan.sense_id.as_node_id().clone(), anchor)]),
                retirements: BTreeSet::new(),
                mint,
            },
        }
    };
    let batch = |edges: Vec<Edge>| ChangeSet {
        scope: Scope::Artifact(artifact.clone()),
        evict_file_paths: Vec::new(),
        nodes: Vec::new(),
        edges,
    };

    let (expect, created) = match initialize_expected {
        // Nothing live to anchor — this transaction opens the lineage, so the
        // anchor states exactly what the mint writes.
        Some(InitializeContentExpected::Missing) => (
            membership(
                ConceptMutationAnchor {
                    expected_snapshot_start: mint_node.version.snapshot_start,
                    expected_aliases: BTreeSet::new(),
                },
                Some(Box::new(ConceptMint {
                    node: mint_node.clone(),
                    expected: InitializeContentExpected::Missing,
                })),
            ),
            true,
        ),
        // A blank row is live, so its real lineage and alias inventory anchor
        // the heal.
        Some(InitializeContentExpected::Blank) => (
            membership(
                observe_concept_mutation_anchor(store, &plan.sense_id, &plan.node_slug).await?,
                Some(Box::new(ConceptMint {
                    node: mint_node.clone(),
                    expected: InitializeContentExpected::Blank,
                })),
            ),
            false,
        ),
        None => (
            membership(
                observe_concept_mutation_anchor(store, &plan.sense_id, &plan.node_slug).await?,
                None,
            ),
            false,
        ),
    };

    match store.apply_cas(batch(edges.clone()), expect).await {
        Ok(_) => Ok(created),
        Err(
            err @ StorageError::CasDrift {
                cause: hylla_storage::CasDriftCause::StaleSnapshot,
                ..
            },
        ) => Err(err.into()),
        Err(err @ StorageError::CasDrift { .. }) if initialize_expected.is_some() => {
            // A rival landed the same sense between planning and this write. Its
            // row is authoritative, so re-anchor on what is live and write the
            // membership alone; anything else is real drift.
            if !converged_after_drift(store, &plan.sense_id, &plan.node_slug).await? {
                return Err(err.into());
            }
            let anchor =
                observe_concept_mutation_anchor(store, &plan.sense_id, &plan.node_slug).await?;
            store
                .apply_cas(batch(edges), membership(anchor, None))
                .await?;
            Ok(false)
        }
        Err(error) => Err(error.into()),
    }
}

/// Re-reads one exact live canonical sense and its complete live alias-source
/// inventory for an immediately-following `ConceptMutation` membership CAS.
async fn observe_concept_mutation_anchor(
    store: &dyn Storage,
    sense_id: &ConceptSenseId,
    expected_slug: &ConceptSlug,
) -> Result<ConceptMutationAnchor, SubmitConceptsError> {
    let Some(existing) = lookup_existing(store, sense_id).await? else {
        return Err(ResolveSenseError::ExactNotLive {
            sense_id: sense_id.clone(),
        }
        .into());
    };
    if existing.reference.slug() != expected_slug {
        return Err(SubmitConceptsError::SelectedNodeMismatch {
            sense_id: sense_id.clone(),
            persisted: existing.reference.slug().clone(),
            expected: expected_slug.clone(),
        });
    }

    let expected_aliases = store
        .edges(EdgeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from("alias-of")],
            to: Some(sense_id.as_node_id().clone()),
            ..Default::default()
        })
        .map_ok(|edge| edge.from)
        .try_collect::<BTreeSet<_>>()
        .await?;
    Ok(ConceptMutationAnchor {
        expected_snapshot_start: existing.snapshot_start,
        expected_aliases,
    })
}

/// A validated live concept plus the exact open lineage observed by preflight.
struct ExistingConcept {
    reference: ConceptSenseRef,
    summary: SmolStr,
    snapshot_start: Snapshot,
}

async fn lookup_existing(
    store: &dyn Storage,
    sense_id: &ConceptSenseId,
) -> Result<Option<ExistingConcept>, SubmitConceptsError> {
    match store.get_node(&Scope::Corpus, sense_id.as_node_id()).await {
        Ok(node) => {
            let reference = ConceptSenseRef::from_node(&node)?;
            if reference.sense_id() != sense_id {
                return Err(SubmitConceptsError::SelectedNodeMismatch {
                    sense_id: sense_id.clone(),
                    persisted: reference.slug().clone(),
                    expected: reference.slug().clone(),
                });
            }
            Ok(Some(ExistingConcept {
                reference,
                summary: node.core.content.map(SmolStr::from).unwrap_or_default(),
                snapshot_start: node.version.snapshot_start,
            }))
        }
        Err(StorageError::NodeNotFound { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

async fn converged_after_drift(
    store: &dyn Storage,
    sense_id: &ConceptSenseId,
    expected_slug: &ConceptSlug,
) -> Result<bool, SubmitConceptsError> {
    match resolve_exact(store, sense_id).await {
        Ok(candidate) => Ok(candidate.sense_id == *sense_id
            && candidate.slug == *expected_slug
            && !candidate.summary.trim().is_empty()),
        Err(ResolveSenseError::ExactNotLive { .. }) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn concept_node_id_is_deterministic_from_the_same_slug() {
        let a = concept_node_id(&ConceptSlug::derive("Binary Search"));
        let b = concept_node_id(&ConceptSlug::derive("binary search"));
        assert_eq!(a, b, "casing/spacing differences must derive the same id");
    }

    #[test]
    fn concept_node_id_differs_across_distinct_slugs() {
        let a = concept_node_id(&ConceptSlug::derive("Binary Search"));
        let b = concept_node_id(&ConceptSlug::derive("Quick Sort"));
        assert_ne!(a, b);
    }

    #[test]
    fn concept_node_id_never_carries_artifact_scope_semantics() {
        // The sentinel prefix is purely a string namespace — proves it isn't
        // accidentally reused as a real ArtifactRef anywhere a caller could
        // observe (concept nodes are always Scope::Corpus, never
        // Scope::Artifact(concept_namespace())).
        let id = concept_node_id(&ConceptSlug::derive("Binary Search"));
        assert!(id.as_str().starts_with("__corpus__@concepts/"));
    }
}
