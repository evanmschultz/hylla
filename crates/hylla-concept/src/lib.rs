//! Cross-domain concept groups: global-per-slug concept nodes, candidate
//! gating, and provenance-carrying analogy/expresses edge minting (SPEC
//! §1.1.18, §1.1.21, §4.10, §7).
//!
//! This crate is pure domain logic — no storage IO, no LLM calls. The
//! embeddings-prefilter + LLM-pairwise-verdict pipeline (SPEC §4.3.2) is a
//! separate unit (a future `analogy` module); this module provides the
//! primitives that pipeline and the storage-backed submission handlers build
//! on: the concept slug (`= concept_id`), candidate gating (rejecting
//! label-only "summaries"), and the one-physical-node-per-slug upsert
//! decision + edge-minting-with-provenance building blocks.

pub mod candidate;
pub mod mint;
pub mod refine;
pub mod slug;

pub use candidate::{CandidateError, ConceptCandidate};
pub use mint::{
    HUMAN_CURATED_PROVENANCE, MintDecision, MintedEdges, REFINE_VERSION, alias_of_edge,
    concept_alias_node, mint_or_resolve, resolve_through_alias, upsert,
};
pub use refine::{RefineContext, RefineError, RefineIntent, RefineOp};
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
    pub mod submit;

    pub use extract_ready::{
        EXTRACT_DONE_KIND, ExtractReadyError, ExtractReadyStatus, MarkExtractDoneOutcome,
        extract_done_marker_id, extract_ready, mark_extract_done,
    };
    pub use link::{LinkCorpusError, LinkCorpusOutcome, link_corpus};
    pub use submit::{
        SubmitConceptOutcome, SubmitConceptRequest, SubmitConceptsError, corpus_concept_namespace,
        submit_concepts,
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
    }
}

use smol_str::SmolStr;

/// A corpus-scoped concept node.
///
/// Concepts are the ONE-global-physical-node-per-slug half of the
/// cross-domain concept-group killer feature (SPEC §1.1.18/§4.10): `slug` is
/// the exclusive cross-artifact join key, and `summary` is a REQUIRED,
/// grounded description — never just the concept's display label, since a
/// label-only "summary" is the degenerate baseline the analogy design
/// explicitly forbids (SPEC-delta CHANGE, `docs/RUST_REWRITE_EVALUATION.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concept {
    /// The stable, corpus-unique identity — doubles as `concept_id`
    /// (SPEC §1.1.18: "slug on a concept.Concept ... immutable post-first-
    /// creation ... cross-artifact joins use slug exclusively").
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
    fn concept_slug_is_the_concept_id() {
        // SPEC §1.1.18/§7: slug = concept_id, the exclusive join key.
        let c = Concept {
            slug: ConceptSlug::derive("Binary Search"),
            summary: SmolStr::from("A search algorithm over sorted collections."),
            domain: SmolStr::from("rust-source"),
        };
        assert_eq!(c.slug.as_str(), "binary-search");
    }
}
