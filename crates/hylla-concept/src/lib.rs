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
pub mod slug;

pub use candidate::{CandidateError, ConceptCandidate};
pub use mint::{HUMAN_CURATED_PROVENANCE, MintDecision, MintedEdges, mint_or_resolve, upsert};
pub use slug::ConceptSlug;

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
