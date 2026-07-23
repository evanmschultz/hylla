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
use crate::mint::{HUMAN_CURATED_PROVENANCE, MintError, upsert};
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
///
/// `pub(crate)` so the E6 extract-done marker
/// ([`crate::handlers::extract_ready`]) writes its per-artifact marker node at
/// the SAME committed band — single-sourcing the BC1 band across every plain
/// corpus-scope node this crate mints, so a marker can never drift onto a
/// working-looking band a GDD/reconcile sweep would destroy.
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

        // Capture the (already gate-checked non-empty) candidate summary BEFORE
        // `upsert` consumes the candidate — the durable summary home (E6/DL-89,
        // R6 closed) is `NodeCore.content`.
        let candidate_summary = candidate.summary.clone();
        // C2 (SOL MAJOR) — first-grounded-summary-wins under a read/apply RACE.
        // This read is taken IMMEDIATELY before the write (no `.await` between it
        // and `apply`, only synchronous node-building), NOT at the top of the loop
        // body, so a concurrent creator's grounded summary that landed after any
        // earlier probe is ADOPTED here rather than clobbered. `upsert` still runs
        // the pure gate (rejects an empty candidate summary) + the one-node-per-slug
        // slug-match invariant; its Created/Expressed split is advisory — the
        // AUTHORITATIVE created flag comes from the post-apply truth check below.
        let before = lookup_existing(store, &slug, &concept_id).await?;
        upsert(before.as_ref(), candidate)?;
        let existed_before = before.is_some();

        // FIRST-*grounded*-summary-wins (SPEC §4.11.1 phase-1 search-first): a HIT
        // with a NON-EMPTY stored summary converges onto the existing global node
        // and PRESERVES its canonical grounded summary. A MISS (`before` is None) OR
        // a HIT whose stored summary is EMPTY — a legacy pre-E6 row written with
        // `content: None` (reconstructs to `SmolStr::default()` in `lookup_existing`)
        // OR C5 (SOL MINOR): a legacy WHITESPACE-only `content: Some("   ")` — is
        // treated identically: the gate-checked non-empty candidate summary is
        // persisted, HEALING the empty/blank durable home. The emptiness test is
        // TRIM-AWARE because `candidate::gate` trims (a whitespace-only summary is
        // rejected there); a non-trim `is_empty()` would let a blank stored summary
        // win forever, never healing (C5). A same-artifact re-submit with a real
        // prior summary reads back its own stored summary here, so the re-write is
        // byte-identical in-place (still an idempotent upsert at the fixed
        // `CONCEPT_VERSION` band).
        let summary_content = before
            .and_then(|c| (!c.summary.trim().is_empty()).then_some(c.summary))
            .unwrap_or(candidate_summary);

        let concept_node = Node {
            core: NodeCore {
                id: concept_id.clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(slug.as_str()),
                locator: None,
                content: Some(summary_content.to_string()),
                veracity: None,
                embedding_rejected: false,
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

        // C2 (SOL MAJOR) post-apply truth check: report `created=true` only when
        // this submission actually minted the surviving canonical node. If a
        // concurrent creator's DIFFERENT non-empty grounded summary is canonical
        // after our apply (it raced in the narrow window between our `before` read
        // and this write), we did NOT create the surviving node — report
        // `created=false` and NEVER re-clobber the stored first-grounded summary.
        // NOTE: plain `apply` is a blind last-write upsert, so two blind FIRST
        // writes that both observe a MISS still leave the later summary canonical
        // (a fully race-free first-grounded-content guarantee needs a CAS upsert,
        // out of this unit's scope); this check keeps the REPORTED `created` flag
        // honest and, combined with the pre-write `before` adopt-existing read,
        // preserves the first grounded summary for the common serialized interleave.
        let canonical = lookup_existing(store, &slug, &concept_id).await?;
        let racer_won = matches!(
            &canonical,
            Some(c) if !c.summary.trim().is_empty() && c.summary != summary_content
        );
        let created = !existed_before && !racer_won;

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

/// Looks up whether a concept node already exists at `concept_id`, reconstructing
/// its REAL grounded summary from the durable home (E6/DL-89, R6 closed:
/// `NodeCore.content`).
///
/// `slug` is authoritative (it derived `concept_id`, so it is always correct);
/// `summary` is the stored `content` — the whole point of the durable home is
/// that a re-read returns the actual grounded prose, never a placeholder. A
/// legacy pre-E6 concept row (written with `content: None`) reconstructs to an
/// empty summary, the ONLY non-truthful case; `submit_concepts` treats that
/// empty reconstruction as a MISS (via a `!stored.is_empty()` filter) and
/// persists the incoming gate-checked candidate summary, so the empty durable
/// home is HEALED the next time that slug is submitted with a real summary.
/// `domain` is NOT persisted on the
/// node (only `summary` has a durable home per the R6 ruling), so it
/// reconstructs empty — [`crate::mint::upsert`] inspects only `existing.slug`,
/// and `submit_concepts` reads back only `existing.summary`, so the empty
/// `domain` is never consulted.
async fn lookup_existing(
    store: &dyn Storage,
    slug: &ConceptSlug,
    concept_id: &NodeId,
) -> Result<Option<Concept>, StorageError> {
    match store.get_node(&Scope::Corpus, concept_id).await {
        Ok(node) => Ok(Some(Concept {
            slug: slug.clone(),
            summary: node.core.content.map(SmolStr::from).unwrap_or_default(),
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
