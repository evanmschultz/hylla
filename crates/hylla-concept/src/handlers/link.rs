//! Store-backed `link_corpus`: runs the embeddings-prefilter + LLM-judge
//! analogy pipeline ([`crate::analogy`]) over a caller-supplied batch of
//! [`LinkConcept`]s and mints `analogous-to` edges with full provenance
//! (SPEC §4.3.2, §7). Edge endpoints are exact sense ids resolved from the
//! live registry, never ids rebuilt from a slug.
//!
//! `concepts` is caller-supplied rather than fetched from storage here: a
//! concept's grounded `summary` has no durable storage column yet (the same
//! model gap [`crate::handlers::submit`] documents), so sourcing the concept
//! batch is the caller's job (e.g. an agent-driven submission trail) — this
//! handler owns the prefilter/judge/mint/persist orchestration GIVEN that
//! batch, which is exactly the part of the pipeline that is genuinely
//! storage-backed (existing-edge lookup for the human-curated-wins rule,
//! and persisting the result).

use std::collections::{HashMap, HashSet};

use futures::StreamExt;
use hylla_config::ThresholdTable;
use hylla_llm::{AnalogyJudge, ConceptCard, Embedder, FallbackEvent, LlmError};
use hylla_model::{ChangeSet, EdgeQuery, NodeId, Scope};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::analogy::{
    AnalogyError, EmbedGuard, PrefilterConcept, embed_and_rank, judge_pairs, thresholds_for,
};
use crate::handlers::resolve::{Registry, ResolveSenseError};
use crate::mint::mint_or_resolve;
use crate::slug::ConceptSlug;
use crate::{AmbiguousConceptSenses, ConceptSenseId, ConceptSenseMatches};

/// How a caller names the concept sense a link endpoint lands on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkSense {
    /// One exact live sense, or a valid single-hop alias of one.
    Exact(ConceptSenseId),
    /// A slug that must resolve to exactly one live sense; zero or many
    /// refuses rather than guesses.
    Slug(ConceptSlug),
}

/// One concept offered to [`link_corpus`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkConcept {
    /// Which live sense this card speaks for.
    pub sense: LinkSense,
    /// Grounded summary the embedder and judge reason over.
    pub summary: SmolStr,
    /// Domain the concept instance came from; only cross-domain pairs link.
    pub domain: SmolStr,
}

/// A [`LinkConcept`] pinned to the canonical sense it resolved to.
struct ResolvedConcept<'a> {
    sense_id: ConceptSenseId,
    slug: ConceptSlug,
    concept: &'a LinkConcept,
}

/// The edge kind minted for an accepted pairwise analogy verdict.
pub const ANALOGOUS_TO: &str = "analogous-to";
/// The edge kind a demoted (human-curated-lost) candidate is persisted
/// under — a DIFFERENT kind than [`ANALOGOUS_TO`] so it never collides with
/// the canonical edge's `(from, to, kind)` identity triple, matching
/// [`crate::mint::MintedEdges`]'s "retained, never discarded" contract.
pub const ANALOGOUS_TO_CANDIDATE: &str = "analogous-to-candidate";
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
    /// Resolving a card's sense failed: an exact id with no live node, or a
    /// corrupt registry row.
    #[error(transparent)]
    Resolve(#[from] ResolveSenseError),
    /// A slug card names more than one live sense.
    #[error(
        "concept slug {slug} names {} live senses; select one by exact sense id",
        candidates.as_slice().len()
    )]
    Ambiguous {
        /// The slug the card carried.
        slug: ConceptSlug,
        /// Every live sense it names, in exact-id order.
        candidates: AmbiguousConceptSenses,
    },
    /// A slug card names no live sense, so there is no node to link.
    #[error("concept slug {slug} names no live sense")]
    NoLiveSense {
        /// The slug the card carried.
        slug: ConceptSlug,
    },
    /// Two cards resolved to one sense, which would pair a sense with itself.
    #[error("concept sense {sense_id} appears more than once in the batch")]
    DuplicateSense {
        /// The sense named twice.
        sense_id: ConceptSenseId,
    },
}

/// Runs prefilter + judge over `concepts`, then mints/persists
/// `analogous-to` edges for every accepted pair, reconciling against any
/// already-persisted edge via [`crate::mint::mint_or_resolve`] (human-
/// curated-wins, SPEC §7).
///
/// Per-model thresholds (SPEC §1.1.25) are looked up in `thresholds` by
/// `embedder.model_id()`/`judge.model_id()` — never a hardcoded constant.
///
/// Every card resolves to its exact live sense BEFORE any embedder call, and
/// each edge lands on that sense's own id — so homonym senses stay distinct.
///
/// # Errors
/// See [`LinkCorpusError`]. `budget` truncation is never an error — it is
/// reported in [`LinkCorpusOutcome::prefilter_truncated`].
pub async fn link_corpus(
    store: &dyn Storage,
    embedder: &dyn Embedder,
    judge: &dyn AnalogyJudge,
    concepts: &[LinkConcept],
    thresholds: &ThresholdTable,
    budget: usize,
    guard: &EmbedGuard,
) -> Result<LinkCorpusOutcome, LinkCorpusError> {
    let embed_threshold = thresholds_for(thresholds, embedder.model_id())?.embed;
    let judge_threshold = thresholds_for(thresholds, judge.model_id())?.judge;

    let resolved = resolve_senses(store, concepts).await?;
    let by_id: HashMap<&str, &ResolvedConcept<'_>> =
        resolved.iter().map(|r| (r.sense_id.as_str(), r)).collect();
    let prefilter_concepts: Vec<PrefilterConcept<'_>> = resolved
        .iter()
        .map(|r| PrefilterConcept {
            id: r.sense_id.as_str(),
            domain: r.concept.domain.as_str(),
            summary: r.concept.summary.as_str(),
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

    let pair_ends: Vec<(&ResolvedConcept<'_>, &ResolvedConcept<'_>)> = prefilter
        .pairs
        .iter()
        .map(|p| (by_id[p.a.as_str()], by_id[p.b.as_str()]))
        .collect();
    let cards: Vec<(ConceptCard<'_>, ConceptCard<'_>)> = pair_ends
        .iter()
        .map(|(a, b)| (to_card(a), to_card(b)))
        .collect();
    let verdicts = judge_pairs(judge, &cards, judge_threshold).await?;

    let mut outcome = LinkCorpusOutcome {
        rejected: verdicts.rejected.len() as u64,
        prefilter_considered: prefilter.considered,
        prefilter_truncated: prefilter.truncated,
        // Every over-cap concept the guard rejected is REPORTED, never silent
        // (§1.1.22).
        fallback_events: prefilter.fallback_events,
        ..Default::default()
    };

    let algo_provenance = SmolStr::from(format!("llm-pairwise-analogy@{}", judge.prompt_version()));
    let mut edges_to_write = Vec::new();
    for accepted in &verdicts.accepted {
        let (a, b) = pair_ends[accepted.pair];
        let (from, to) = ordered_ids(&a.sense_id, &b.sense_id);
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

/// Resolves every card against ONE registry read. Zero or many live senses
/// for a slug refuses; nothing here derives an id from a slug.
async fn resolve_senses<'a>(
    store: &dyn Storage,
    concepts: &'a [LinkConcept],
) -> Result<Vec<ResolvedConcept<'a>>, LinkCorpusError> {
    let registry = Registry::load(store).await?;
    let mut seen = HashSet::new();
    let mut resolved = Vec::with_capacity(concepts.len());
    for concept in concepts {
        let candidate = match &concept.sense {
            LinkSense::Exact(sense_id) => registry.exact(sense_id)?,
            LinkSense::Slug(slug) => match registry.slug_matches(slug)? {
                ConceptSenseMatches::One(candidate) => candidate,
                ConceptSenseMatches::Many(candidates) => {
                    return Err(LinkCorpusError::Ambiguous {
                        slug: slug.clone(),
                        candidates,
                    });
                }
                ConceptSenseMatches::Zero => {
                    return Err(LinkCorpusError::NoLiveSense { slug: slug.clone() });
                }
            },
        };
        if !seen.insert(candidate.sense_id.clone()) {
            return Err(LinkCorpusError::DuplicateSense {
                sense_id: candidate.sense_id,
            });
        }
        resolved.push(ResolvedConcept {
            sense_id: candidate.sense_id,
            slug: candidate.slug,
            concept,
        });
    }
    Ok(resolved)
}

/// Projects a resolved concept into the judge-ready [`ConceptCard`] shape.
fn to_card<'a>(r: &'a ResolvedConcept<'_>) -> ConceptCard<'a> {
    ConceptCard {
        slug: r.slug.as_str(),
        domain: r.concept.domain.as_str(),
        summary: r.concept.summary.as_str(),
    }
}

/// Orders a pair by exact id, so the same pair always stores under one
/// `(from, to)` direction whichever side the prefilter ranked first.
fn ordered_ids(a: &ConceptSenseId, b: &ConceptSenseId) -> (NodeId, NodeId) {
    if a.as_str() <= b.as_str() {
        (a.as_node_id().clone(), b.as_node_id().clone())
    } else {
        (b.as_node_id().clone(), a.as_node_id().clone())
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
        let a = ConceptSenseId::legacy(&ConceptSlug::from_raw("binary-search")).expect("legacy id");
        let b = ConceptSenseId::from_mint_key(uuid::Uuid::from_u128(
            0x4d1c_2b3a_9f8e_4a7b_8c6d_5e4f_3a2b_1c0d,
        ))
        .expect("v4 key");
        assert_eq!(ordered_ids(&a, &b), ordered_ids(&b, &a));
    }
}
