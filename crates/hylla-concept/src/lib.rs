//! Cross-domain concept groups: exact graph-native concept-sense identities,
//! candidate gating, and provenance-carrying analogy/expresses edge minting
//! (SPEC §1.1.18, §1.1.21, §4.10, §7; DL-116).
//!
//! This crate is pure domain logic — no storage IO, no LLM calls. The
//! embeddings-prefilter + LLM-pairwise-verdict pipeline (SPEC §4.3.2) is a
//! separate unit (a future `analogy` module); this module provides the
//! primitives that pipeline and the storage-backed submission handlers build
//! on: exact corpus-node sense identities, immutable human/path slugs,
//! candidate gating (rejecting label-only "summaries"), and compatibility
//! upsert + edge-minting-with-provenance building blocks.

pub mod candidate;
pub mod lower;
pub mod mint;
pub mod policy;
pub mod refine;
pub mod sense;
pub mod slug;

pub use candidate::{CandidateError, ConceptCandidate};
pub use lower::{LiveRefineState, LowerError, lower};
pub use mint::{
    HUMAN_CURATED_PROVENANCE, MintedEdges, REFINE_VERSION, concept_sense_alias_node,
    mint_or_resolve, resolve_sense_through_alias, sense_alias_of_edge,
};
pub use refine::{RefineContext, RefineError, RefineIntent, RefineOp};
pub use sense::{
    AmbiguousConceptSenses, ConceptAliasRef, ConceptAliasRefError, ConceptLabelRef,
    ConceptSenseCandidate, ConceptSenseId, ConceptSenseIdError, ConceptSenseMatchError,
    ConceptSenseMatches, ConceptSenseRef, ConceptSenseRefError, SenseMintKey, SenseSelection,
};
pub use slug::ConceptSlug;

/// Storage-backed submission handlers: the `Storage`-port-consuming half of
/// this crate the module doc above promises, built directly on
/// [`candidate`]/[`mint`]/[`slug`] and [`analogy`]. Each file-backed
/// submodule owns one MCP-tool-shaped handler; declared inline here (like
/// [`analogy`] below) rather than via a separate `handlers/mod.rs` so the
/// crate's whole module tree stays visible from this one file.
pub mod handlers {
    pub mod extract_ready;
    pub mod link;
    pub mod refine;
    pub mod resolve;
    pub mod submit;
    pub mod submit_sequence;
    pub mod verdict;

    pub use extract_ready::{
        CONTAINER_EXTRACT_DONE_KIND, ContainerFrontier, ContainerGrounding, EXTRACT_DONE_KIND,
        ExtractReadyError, ExtractReadyStatus, MarkExtractDoneOutcome, container_extract_marker_id,
        container_grounding, extract_containers, extract_done_marker_id, extract_ready,
        mark_container_extracted, mark_extract_done,
    };
    pub use link::{LinkConcept, LinkCorpusError, LinkCorpusOutcome, LinkSense, link_corpus};
    pub use refine::{RefineConceptsError, RefineOutcome, refine_concepts};
    pub use resolve::{ResolveSenseError, ResolveSlugResult, resolve_exact, resolve_slug};
    pub use submit::{
        SelectedSubmitConceptRequest, SubmitConceptOutcome, SubmitConceptRequest,
        SubmitConceptsError, corpus_concept_namespace, submit_concepts, submit_selected_concepts,
    };
    pub use submit_sequence::{
        ConceptBatch, ConceptBatchOutcome, ConceptHost, ConceptSubmission, ConceptSubmitError,
        JudgeRouteField, PrefilterEmbedding, ScopedPairError, SubmittedVerdict, VerdictSubmission,
        VerdictSubmitError, queue_analogy_candidates, scoped_pair, source_id_is_within_artifact,
        submit_concept_batch, submit_judge_verdict,
    };
    pub use verdict::{
        ANALOGOUS_TO, ANALOGOUS_TO_CANDIDATE, ANALOGY_CANDIDATE, ANALOGY_REJECTED,
        ANALOGY_VERDICT_KIND, AnalogyPairId, AnalogyPairIdError, AnalogyQueueError, CandidatePlan,
        PairCard, PairContext, PendingPair, PendingPairs, PrefilterRun, QueueOutcome, QueuedPair,
        RecordedVerdict, VerdictDecision, land_recorded_verdicts, pair_context, pending_pairs,
        plan_candidates, record_verdict,
    };
}

/// Cross-domain concept analogy: embeddings PREFILTER + LLM pairwise
/// VERDICT (SPEC §4.3.2), with per-model thresholds sourced from
/// `hylla-config` (§1.1.25 — never a hardcoded constant).
///
/// An inline module rather than a separate `analogy.rs`/`analogy/mod.rs`
/// file: its three concerns (`prefilter`, `verdict`, `threshold`) are each
/// their own file-backed submodule declared directly here, and
/// `AnalogyError` is the one error type all three share.
pub mod analogy {
    use thiserror::Error;

    pub mod prefilter;
    pub mod threshold;
    pub mod verdict;

    pub use prefilter::{
        EmbedGuard, PrefilterConcept, PrefilterOutcome, RankedPair, embed_and_rank, rank_pairs,
    };
    pub use threshold::thresholds_for;
    pub use verdict::{
        AcceptedPair, ChatAnalogyJudge, RejectReason, RejectedPair, VerdictOutcome, judge_pairs,
    };

    /// Errors from the analogy pipeline: a per-model threshold lookup miss,
    /// an underlying LLM-seam failure, or a caller-bug input shape. Typed so
    /// callers branch on the variant (e.g. treat `MissingModelThresholds`
    /// distinctly from a transport failure) rather than string-matching.
    #[derive(Debug, Error)]
    pub enum AnalogyError {
        /// Per-model threshold lookup failed (SPEC §1.1.25) — no configured
        /// threshold for the exact model id this pipeline ran with.
        #[error(transparent)]
        Config(#[from] hylla_config::ConfigError),
        /// The embedder or judge call itself failed.
        #[error(transparent)]
        Llm(#[from] hylla_llm::LlmError),
        /// The §6.3.2.3 over-cap fallback phase matrix rejected the
        /// configured policy for the embedding phase (e.g. `resummarize` on a
        /// content embedding, or an unknown policy token) — a fail-loud typed
        /// invalidity, never a silent coercion.
        #[error(transparent)]
        Fallback(#[from] hylla_llm::FallbackMatrixError),
        /// `embed_and_rank` was called with zero concepts — a caller bug,
        /// not a valid "no candidates" result.
        #[error("cannot prefilter an empty concept batch")]
        EmptyBatch,
        /// The embedder returned a different number of vectors than inputs
        /// given — a provider bug that must surface loudly, never be
        /// silently truncated or zip-padded away.
        #[error("embedder returned {actual} vectors for {expected} inputs")]
        EmbeddingCountMismatch {
            /// Number of summaries sent to the embedder.
            expected: usize,
            /// Number of vectors the embedder actually returned.
            actual: usize,
        },
        /// Two vectors of different widths: a cosine over them would compare
        /// only their common prefix, so the score would be fabricated. Checked
        /// whether or not a width was declared.
        #[error(
            "embedding width mismatch: `{first}` has {first_width} values, `{other}` has {other_width}"
        )]
        EmbeddingWidthMismatch {
            /// The concept whose width every other vector is held to.
            first: smol_str::SmolStr,
            /// Its vector length.
            first_width: usize,
            /// The first concept found at a different width.
            other: smol_str::SmolStr,
            /// That concept's vector length.
            other_width: usize,
        },
    }
}

use smol_str::SmolStr;

/// A corpus-scoped concept node.
///
/// The exact corpus `NodeId` carried by the graph node is authoritative sense
/// identity (DL-116). This compatibility domain projection intentionally keeps
/// only the immutable human/path `slug`; storage-backed CS1 code pairs it with
/// [`ConceptSenseId`] rather than reconstructing identity from the slug.
/// `summary` remains REQUIRED and grounded — never just the display label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concept {
    /// The immutable human/path label. Equal slug text does not prove equal
    /// meaning and multiple exact senses may share it.
    pub slug: ConceptSlug,
    /// The grounded, containment-summarized description this concept's
    /// embedding and analogy judgment are computed over. Required: a
    /// concept with no summary cannot be minted (see [`candidate::gate`]).
    pub summary: SmolStr,
    /// The domain this concept instance was first extracted from (e.g.
    /// `"rust-source"`, `"paper-pdf"`) — analogy across domains is the
    /// point; same-domain matches are the "cheap floor" slug-match already
    /// covers (SPEC §4.3.2).
    pub domain: SmolStr,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn concept_slug_is_the_immutable_human_key() {
        let c = Concept {
            slug: ConceptSlug::derive("Binary Search"),
            summary: SmolStr::from("A search algorithm over sorted collections."),
            domain: SmolStr::from("rust-source"),
        };
        assert_eq!(c.slug.as_str(), "binary-search");
    }
}
