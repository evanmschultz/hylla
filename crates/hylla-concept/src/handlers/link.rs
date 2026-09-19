//! Store-backed `link_corpus`: runs the embeddings-prefilter + LLM-judge
//! analogy pipeline ([`crate::analogy`]) over a caller-supplied batch of
//! corpus [`Concept`]s and mints `analogous-to` edges with full provenance
//! (SPEC §4.3.2, §7).
//!
//! `concepts` is caller-supplied rather than fetched from storage here: a
//! concept's grounded `summary` has no durable storage column yet (the same
//! model gap [`crate::handlers::submit`] documents), so sourcing the concept
//! batch is the caller's job (e.g. an agent-driven submission trail) — this
//! handler owns the prefilter/judge/mint/persist orchestration GIVEN that
//! batch, which is exactly the part of the pipeline that is genuinely
//! storage-backed (existing-edge lookup for the human-curated-wins rule,
//! and persisting the result).

use std::collections::HashMap;

use futures::StreamExt;
use hylla_config::ThresholdTable;
use hylla_llm::{AnalogyJudge, ConceptCard, Embedder, FallbackEvent, LlmError};
use hylla_model::{ChangeSet, EdgeQuery, NodeId, Scope};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::Concept;
use crate::analogy::{
    AnalogyError, EmbedGuard, PrefilterConcept, embed_and_rank, judge_pairs, thresholds_for,
};
use crate::handlers::submit::concept_node_id;
use crate::mint::mint_or_resolve;
use crate::slug::ConceptSlug;

/// The edge kind minted for an accepted pairwise analogy verdict.
const ANALOGOUS_TO: &str = "analogous-to";
/// The edge kind a demoted (human-curated-lost) candidate is persisted
/// under — a DIFFERENT kind than [`ANALOGOUS_TO`] so it never collides with
/// the canonical edge's `(from, to, kind)` identity triple, matching
/// [`crate::mint::MintedEdges`]'s "retained, never discarded" contract.
const ANALOGOUS_TO_CANDIDATE: &str = "analogous-to-candidate";
/// The fixed corpus-scope version every analogy edge is written at — COMMITTED
/// band 1 (`1 * SCALE`), same idempotent-re-run rationale as
/// `handlers::submit::CONCEPT_VERSION`.
///
/// **BC1 (DL-18/DL-25): committed-band, never raw band-0.** A raw `Snapshot(1)`
/// is `is_working()`-true (`1 % SCALE != 0`) and a reconcile / GDD residue sweep
/// could destroy these analogy edges as stranded working state. `Snapshot::SCALE`
/// is committed-by-construction. Raw committed literal (not
/// `Snapshot::committed(1)`) for the same fixed-band/const reason spelled out on
/// `CONCEPT_VERSION`.
const ANALOGY_VERSION: hylla_model::Snapshot = hylla_model::Snapshot(hylla_model::Snapshot::SCALE);

/// Counts describing what [`link_corpus`] did.
///
/// Not `Copy`: [`Self::fallback_events`] owns a `Vec`, since every over-cap
/// concept the embeddings guard rejected must be REPORTED (§1.1.22), never
/// summarized to a bare count.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LinkCorpusOutcome {
    /// Pairs the judge accepted and this call persisted as canonical
    /// `analogous-to` edges (including converged-to-existing cases).
    pub accepted: u64,
    /// Pairs the judge rejected (not analogous, or below the judge
    /// threshold) — never persisted.
    pub rejected: u64,
    /// Accepted pairs whose candidate lost to an existing human-curated
    /// edge and were persisted as a demoted `analogous-to-candidate` edge
    /// instead of canonical.
    pub demoted: u64,
    /// How many cross-domain pairs cleared the embed threshold before the
    /// prefilter's `budget` truncation (SPEC §1.1.22 no silent caps).
    pub prefilter_considered: usize,
    /// Whether `budget` actually cut candidates the embed threshold kept.
    pub prefilter_truncated: bool,
    /// Every over-cap concept the embeddings pre-flight guard rejected, as a
    /// REPORTED [`FallbackEvent`] (§6.3.2, §1.1.22 NO SILENT CAPS): the summary
    /// was excluded from prefilter ranking but never silently dropped.
    pub fallback_events: Vec<FallbackEvent>,
}

/// Errors from [`link_corpus`].
#[derive(Debug, Error)]
pub enum LinkCorpusError {
    /// The embeddings prefilter stage failed.
    #[error(transparent)]
    Prefilter(#[from] AnalogyError),
    /// The LLM pairwise judge stage failed.
    #[error(transparent)]
    Judge(#[from] LlmError),
    /// A storage read or write failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// Runs prefilter + judge over `concepts`, then mints/persists
/// `analogous-to` edges for every accepted pair, reconciling against any
/// already-persisted edge via [`crate::mint::mint_or_resolve`] (human-
/// curated-wins, SPEC §7).
///
/// Per-model thresholds (SPEC §1.1.25) are looked up in `thresholds` by
/// `embedder.model_id()`/`judge.model_id()` — never a hardcoded constant.
///
/// # Errors
/// See [`LinkCorpusError`]. `budget` truncation is never an error — it is
/// reported in [`LinkCorpusOutcome::prefilter_truncated`].
pub async fn link_corpus(
    store: &dyn Storage,
    embedder: &dyn Embedder,
    judge: &dyn AnalogyJudge,
    concepts: &[Concept],
    thresholds: &ThresholdTable,
    budget: usize,
    guard: &EmbedGuard,
) -> Result<LinkCorpusOutcome, LinkCorpusError> {
    let embed_threshold = thresholds_for(thresholds, embedder.model_id())?.embed;
    let judge_threshold = thresholds_for(thresholds, judge.model_id())?.judge;

    let by_slug: HashMap<&str, &Concept> = concepts.iter().map(|c| (c.slug.as_str(), c)).collect();
    let prefilter_concepts: Vec<PrefilterConcept<'_>> = concepts
        .iter()
        .map(|c| PrefilterConcept {
            slug: c.slug.as_str(),
            domain: c.domain.as_str(),
            summary: c.summary.as_str(),
        })
        .collect();

    let prefilter = embed_and_rank(
        embedder,
        &prefilter_concepts,
        embed_threshold,
        budget,
        guard,
    )
    .await?;

    let cards: Vec<(ConceptCard<'_>, ConceptCard<'_>)> = prefilter
        .pairs
        .iter()
        .map(|p| {
            (
                to_card(by_slug[p.a.as_str()]),
                to_card(by_slug[p.b.as_str()]),
            )
        })
        .collect();
    let verdicts = judge_pairs(judge, &cards, judge_threshold).await?;

    let mut outcome = LinkCorpusOutcome {
        rejected: verdicts.rejected.len() as u64,
        prefilter_considered: prefilter.considered,
        prefilter_truncated: prefilter.truncated,
        // Surface every over-cap concept the guard rejected — REPORTED, never
        // silent (§1.1.22). `prefilter.pairs` is already consumed into `cards`,
        // so moving this field is sound.
        fallback_events: prefilter.fallback_events,
        ..Default::default()
    };

    let algo_provenance = SmolStr::from(format!("llm-pairwise-analogy@{}", judge.prompt_version()));
    let mut edges_to_write = Vec::new();
    for accepted in &verdicts.accepted {
        let (from, to) = ordered_ids(&accepted.a, &accepted.b);
        let candidate_edge = hylla_model::Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from(ANALOGOUS_TO)),
            scope: Scope::Corpus,
            algo_provenance: algo_provenance.clone(),
            confidence: accepted.verdict.confidence,
            confidence_tier: hylla_model::ConfidenceTier::Inferred,
            veracity: None,
            span: None,
            version: hylla_model::SnapshotWindow::open(ANALOGY_VERSION),
        };
        let existing = lookup_existing_edge(store, &from, &to).await?;
        let minted = mint_or_resolve(existing, candidate_edge);

        edges_to_write.push(minted.canonical);
        outcome.accepted += 1;
        if let Some(mut demoted) = minted.demoted_candidate {
            demoted.relation_kind = Some(SmolStr::from(ANALOGOUS_TO_CANDIDATE));
            edges_to_write.push(demoted);
            outcome.demoted += 1;
        }
    }

    if !edges_to_write.is_empty() {
        store
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: edges_to_write,
            })
            .await?;
    }

    Ok(outcome)
}

/// Projects a [`Concept`] into the judge-ready [`ConceptCard`] shape.
fn to_card(c: &Concept) -> ConceptCard<'_> {
    ConceptCard {
        slug: c.slug.as_str(),
        domain: c.domain.as_str(),
        summary: c.summary.as_str(),
    }
}

/// Orders a pair's node ids by lexical slug order, so the same pair always
/// stores under one canonical `(from, to)` direction regardless of which
/// side the prefilter happened to rank first.
fn ordered_ids(a: &SmolStr, b: &SmolStr) -> (NodeId, NodeId) {
    if a.as_str() <= b.as_str() {
        (
            concept_node_id(&ConceptSlug::from_raw(a.clone())),
            concept_node_id(&ConceptSlug::from_raw(b.clone())),
        )
    } else {
        (
            concept_node_id(&ConceptSlug::from_raw(b.clone())),
            concept_node_id(&ConceptSlug::from_raw(a.clone())),
        )
    }
}

/// Looks up the current canonical `analogous-to` edge (if any) between
/// `from` and `to`, for [`crate::mint::mint_or_resolve`]'s human-curated-
/// wins reconciliation.
async fn lookup_existing_edge(
    store: &dyn Storage,
    from: &NodeId,
    to: &NodeId,
) -> Result<Option<hylla_model::Edge>, StorageError> {
    let mut stream = store.edges(EdgeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![SmolStr::from(ANALOGOUS_TO)],
        from: Some(from.clone()),
        to: Some(to.clone()),
        snapshot: None,
    });
    match stream.next().await {
        Some(Ok(edge)) => Ok(Some(edge)),
        Some(Err(e)) => Err(e),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn ordered_ids_is_symmetric_regardless_of_input_order() {
        let a = SmolStr::from("binary-search");
        let b = SmolStr::from("bisection-method");
        assert_eq!(ordered_ids(&a, &b), ordered_ids(&b, &a));
    }
}
