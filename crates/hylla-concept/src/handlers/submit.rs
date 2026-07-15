//! Store-backed `hylla_submit_concepts`: converts caller-submitted concept
//! candidates into the storage writes the one-physical-node-per-slug
//! contract requires (SPEC §1.1.18, §4.10) — a corpus-scope `concept.Concept`
//! node upsert plus artifact-scoped `expresses` edges from the submitting
//! artifact's nodes to it.
//!
//! This is the storage-backed half `hylla-concept`'s crate doc promises on
//! top of the pure [`crate::mint`]/[`crate::candidate`] primitives: those
//! modules decide WHAT to do (create vs. converge), this module does the
//! actual `Storage::get_node`/`Storage::apply` IO.

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::Concept;
use crate::candidate::ConceptCandidate;
use crate::mint::{HUMAN_CURATED_PROVENANCE, MintDecision, MintError, upsert};
use crate::slug::ConceptSlug;

/// The fixed corpus-scope version every concept node is written at — COMMITTED
/// band 1 (`1 * SCALE`), the band-encoded equivalent of the old raw `version 1`.
///
/// Mirrors the Go MVP's "fixed CorpusVersion" trick
/// (`docs/RUST_REWRITE_EVALUATION.md` Q2 evidence: "the fixed-version trick
/// (equal-version upsert is never a forward-only rewind) is subtle and
/// load-bearing — port it verbatim"): writing every concept node at the SAME
/// `version_start` means a re-submit of the same slug is an in-place
/// idempotent upsert in `hylla-storage-libsql`'s `apply()`, never a
/// forward-only rejection or a spurious new history row.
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
const CONCEPT_VERSION: Snapshot = Snapshot(Snapshot::SCALE);

/// The identity namespace concept-node ids are built under.
///
/// `NodeIdBuilder::new` requires an [`ArtifactRef`] prefix; concept nodes
/// live at [`Scope::Corpus`] (never [`Scope::Artifact`]), so this value is
/// used ONLY to give every concept id a stable string prefix — it plays no
/// part in scoping, which is carried entirely by `Scope::Corpus` on the node
/// itself.
///
/// **Single source of truth (unit U2):** this fn body is the ONLY place the
/// two corpus-concept namespace segments are ever paired directly. Every
/// other consumer of the corpus-concept id prefix — `hylla-search`'s
/// `get_community` fixtures, `hylla-mcp`'s analytics fixtures, and any
/// future one — MUST call [`corpus_concept_namespace`] instead of minting
/// its own `ArtifactRef`. Two crates independently hardcoded the pair with
/// the segments SWAPPED (`artifact_id` and `branch` transposed), building an
/// id that silently diverges from prod's — drift this constructor makes
/// structurally impossible.
pub fn corpus_concept_namespace() -> ArtifactRef {
    ArtifactRef::new("__corpus__", "concepts").expect("static valid ArtifactRef")
}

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
/// Each request is applied as two atomic `Storage::apply` batches (a
/// corpus-scope batch for the concept node, an artifact-scope batch for its
/// `expresses` edges) rather than one, because a single [`ChangeSet`] never
/// mixes scopes (SPEC: concept NODES are corpus-scoped, `expresses` EDGES
/// are artifact-scoped — see `hylla_model::changeset` doc comment).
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

        let existing = lookup_existing(store, &slug, &concept_id).await?;
        let decision = upsert(existing.as_ref(), candidate)?;
        let created = matches!(decision, MintDecision::Created(_));

        let concept_node = Node {
            core: NodeCore {
                id: concept_id.clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(slug.as_str()),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(CONCEPT_VERSION),
            enrichment: None,
        };
        store
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept_node],
                edges: Vec::new(),
            })
            .await?;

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

/// Looks up whether a concept node already exists at `concept_id`.
///
/// `hylla_model::Node` has no durable field for a concept's `summary`/
/// `domain` text yet (a tracked model gap —
/// `docs/RUST_REWRITE_EVALUATION.md`'s "Concept-summary ownership gap"), so
/// the reconstructed [`Concept`] carries only a real `slug` (derived from the
/// same deterministic lookup that produced `concept_id`, so it is always
/// correct) and placeholder `summary`/`domain` — [`crate::mint::upsert`]
/// only ever inspects `existing.slug` when deciding `Created` vs.
/// `Expressed`, so the placeholders are never read.
async fn lookup_existing(
    store: &dyn Storage,
    slug: &ConceptSlug,
    concept_id: &NodeId,
) -> Result<Option<Concept>, StorageError> {
    match store.get_node(&Scope::Corpus, concept_id).await {
        Ok(_node) => Ok(Some(Concept {
            slug: slug.clone(),
            summary: SmolStr::default(),
            domain: SmolStr::default(),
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
