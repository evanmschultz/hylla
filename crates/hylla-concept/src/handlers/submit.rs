//! Store-backed `hylla_submit_concepts`: converts caller-submitted concept
//! candidates into the storage writes the one-physical-node-per-slug
//! contract requires (SPEC §1.1.18, §4.10) — a corpus-scope `concept.Concept`
//! node upsert plus artifact-scoped `expresses` edges from the submitting
//! artifact's nodes to it.
//!
//! This is the storage-backed half `hylla-concept`'s crate doc promises on
//! top of the pure [`crate::mint`]/[`crate::candidate`] primitives: those
//! modules decide WHAT to do (create vs. converge), this module does the
//! actual `Storage::get_node`/`Storage::apply_cas` IO.

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::traits::InitializeContentExpected;
use hylla_storage::{CasExpectation, CasIntent, Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::Concept;
use crate::candidate::ConceptCandidate;
use crate::mint::{HUMAN_CURATED_PROVENANCE, MintError, upsert};
use crate::slug::ConceptSlug;

/// The default corpus-scope version for fresh concept nodes — COMMITTED band 1
/// (`1 * SCALE`), the band-encoded equivalent of the old raw `version 1`.
///
/// Mirrors the Go MVP's "fixed CorpusVersion" trick
/// (`docs/RUST_REWRITE_EVALUATION.md` Q2 evidence: "the fixed-version trick
/// (equal-version upsert is never a forward-only rewind) is subtle and
/// load-bearing — port it verbatim"): a normal fresh `Missing` initialization
/// uses this fixed lineage, and later grounded submissions converge without a
/// node write. A legacy `Blank` heal is the exception: it preserves the exact
/// open `version_start` observed by the caller, so healing a later lineage is
/// an in-place update rather than a backward write or history remint.
///
/// **BC1 (DL-18/DL-25): committed-band, never a raw band-0 value.** The old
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
/// ([`crate::handlers::extract_ready`]) writes its per-artifact marker node at
/// the SAME committed band — single-sourcing the BC1 band across every plain
/// corpus-scope node this crate freshly mints, so a marker can never drift onto
/// a working-looking band a GDD/reconcile sweep would destroy.
pub(crate) const CONCEPT_VERSION: Snapshot = Snapshot(Snapshot::SCALE);

/// The identity namespace concept-node ids are built under — MOVED to
/// `hylla-model` (`scope.rs`) in D2 so [`hylla_model::NodeCore::validate`]'s AF8
/// id↔scope coherence check and this constructor share ONE definition (the
/// validator must agree with the constructor). Re-exported here so every
/// existing `hylla_concept::handlers::corpus_concept_namespace` call site
/// (`hylla-search` community fixtures, `hylla-mcp` analytics fixtures) keeps
/// compiling unchanged. U2 single-source is PRESERVED and strengthened: the
/// pairing now lives in the leaf crate the whole workspace already depends on.
pub use hylla_model::corpus_concept_namespace;

/// Builds the deterministic corpus-scope [`NodeId`] for a concept slug — the
/// same slug always derives the same id, which is what makes
/// [`submit_concepts`]'s `get_node` convergence lookup work.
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

/// Per-concept result of [`submit_concepts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitConceptOutcome {
    /// The concept's stable identity.
    pub slug: ConceptSlug,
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
    /// A storage read or write failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Submits `requests` from `artifact`: for each, converges/mints the
/// corpus-scope concept node (SPEC §1.1.18 one-physical-node-per-slug) and
/// writes artifact-scoped `expresses` edges from `node_ids` to it.
///
/// A missing/blank concept node is initialized through one corpus-scope
/// `Storage::apply_cas`; `expresses` edges use a separate artifact-scope
/// `Storage::apply` because a single [`ChangeSet`] never mixes scopes.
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
    let mut outcomes = Vec::with_capacity(requests.len());

    for req in requests {
        let candidate = ConceptCandidate {
            name: req.name,
            summary: req.summary,
            domain: req.domain,
        };
        let slug = candidate.slug();
        let concept_id = concept_node_id(&slug);

        // Capture the (already gate-checked non-empty) candidate summary BEFORE
        // `upsert` consumes the candidate — the durable summary home (E6/DL-89,
        // R6 closed) is `NodeCore.content`.
        let candidate_summary = candidate.summary.clone();
        // The sole caller pre-read chooses convergence vs InitializeContent.
        // `upsert` still runs the pure gate (including trim-nonblank summary)
        // plus the one-node-per-slug slug-match invariant before any write.
        let before = lookup_existing(store, &slug, &concept_id).await?;
        upsert(before.as_ref().map(|existing| &existing.concept), candidate)?;
        let initialize_expected = match before.as_ref() {
            None => Some(InitializeContentExpected::Missing),
            Some(existing) if existing.concept.summary.trim().is_empty() => {
                Some(InitializeContentExpected::Blank)
            }
            Some(_) => None,
        };
        let expected_version_start = before
            .as_ref()
            .map_or(CONCEPT_VERSION, |existing| existing.version_start);

        let concept_node = Node {
            core: NodeCore {
                id: concept_id.clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(slug.as_str()),
                locator: None,
                content: Some(candidate_summary.to_string()),
                veracity: None,
                embedding_rejected: false,
            },
            // Missing mints at the fixed concept band; Blank heals in place at
            // the exact open lineage observed by the sole caller lookup.
            version: SnapshotWindow::open(expected_version_start),
            enrichment: None,
        };
        // AF32: the one caller pre-read above selects convergence, expected
        // physical absence, or expected legacy trim-blank content. The adapter
        // rechecks that exact state inside BEGIN IMMEDIATE; no concept-local SQL
        // or second caller pre-read exists.
        let mut created = false;
        if let Some(expected) = initialize_expected {
            let write = store
                .apply_cas(
                    ChangeSet {
                        scope: Scope::Corpus,
                        evict_file_paths: Vec::new(),
                        nodes: vec![concept_node],
                        edges: Vec::new(),
                    },
                    CasExpectation {
                        node_id: concept_id.clone(),
                        // Blank healing anchors the exact open lineage observed
                        // by the sole caller pre-read. Missing ignores this field.
                        expected_version_start,
                        intent: CasIntent::InitializeContent { expected },
                    },
                )
                .await;
            match write {
                Ok(_) => {
                    // Because the transaction matched the explicit expected
                    // state, only a successful Missing CAS physically created.
                    created = expected == InitializeContentExpected::Missing;
                }
                Err(err @ StorageError::CasDrift { .. }) => {
                    // A competing initializer may have won after our one pre-read.
                    // Converge only when a post-drift truth read proves a grounded
                    // non-blank summary; a still-missing/blank target propagates
                    // the original typed drift.
                    let converged = matches!(
                        lookup_existing(store, &slug, &concept_id).await,
                        Ok(Some(existing)) if !existing.concept.summary.trim().is_empty()
                    );
                    if !converged {
                        return Err(err.into());
                    }
                }
                Err(err) => return Err(err.into()),
            }
        }

        let edges: Vec<Edge> = req
            .node_ids
            .iter()
            .map(|from| Edge {
                from: from.clone(),
                to: concept_id.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("expresses")),
                scope: Scope::Artifact(artifact.clone()),
                algo_provenance: SmolStr::from(HUMAN_CURATED_PROVENANCE),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                version: SnapshotWindow::open(edge_version),
            })
            .collect();
        let expresses_written = edges.len() as u64;
        if !edges.is_empty() {
            store
                .apply(ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges,
                })
                .await?;
        }

        outcomes.push(SubmitConceptOutcome {
            slug,
            created,
            expresses_written,
        });
    }

    Ok(outcomes)
}

/// A concept reconstructed from storage plus the exact open lineage observed by
/// the caller's sole lookup. The version anchor is required when
/// `InitializeContentExpected::Blank` is selected.
struct ExistingConcept {
    concept: Concept,
    version_start: Snapshot,
}

/// Looks up whether an OPEN concept node exists at `concept_id`, preserving its
/// `version_start` and reconstructing its REAL grounded summary from the durable
/// home (E6/DL-89, R6 closed: `NodeCore.content`).
///
/// `slug` is authoritative (it derived `concept_id`, so it is always correct);
/// `summary` is the stored `content` — the whole point of the durable home is
/// that a re-read returns the actual grounded prose, never a placeholder. A
/// legacy pre-E6 concept row (written with `content: None` or trim-blank
/// content) reconstructs to a blank summary; `submit_concepts` selects the
/// explicit `Blank` CAS state and passes this lookup's exact `version_start`.
/// The adapter heals only if that lineage is still the one open blank row.
/// `domain` is NOT persisted on the
/// node (only `summary` has a durable home per the R6 ruling), so it
/// reconstructs empty — [`crate::mint::upsert`] inspects only `existing.slug`,
/// and `submit_concepts` reads back only `existing.concept.summary`, so the empty
/// `domain` is never consulted.
async fn lookup_existing(
    store: &dyn Storage,
    slug: &ConceptSlug,
    concept_id: &NodeId,
) -> Result<Option<ExistingConcept>, StorageError> {
    match store.get_node(&Scope::Corpus, concept_id).await {
        Ok(node) => Ok(Some(ExistingConcept {
            concept: Concept {
                slug: slug.clone(),
                summary: node.core.content.map(SmolStr::from).unwrap_or_default(),
                domain: SmolStr::default(),
            },
            version_start: node.version.version_start,
        })),
        Err(StorageError::NodeNotFound { .. }) => Ok(None),
        Err(e) => Err(e),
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
