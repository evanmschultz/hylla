//! Concept minting: the ONE-global-physical-node-per-slug upsert decision
//! (SPEC §1.1.18, §4.10) and provenance-carrying edge minting with the
//! human-curated-wins rule (SPEC §4.1, §7).
//!
//! Both halves are pure functions over already-looked-up state (`Option<T>`
//! for "does a node/edge already exist at this slug/pair"), never a storage
//! client — the actual lookup+write is the storage-backed submission
//! handler's job (a separate unit). Keeping this pure makes the decision
//! logic itself exhaustively testable without a database.

use hylla_model::{ConfidenceTier, Edge};
use thiserror::Error;

use crate::Concept;
use crate::candidate::{CandidateError, ConceptCandidate};
use crate::slug::ConceptSlug;

/// The reserved `algo_provenance` value marking a human-curated edge/concept
/// (SPEC §4.1: `algo_provenance` is `<algo-name>@<semver>` or
/// `human-curated`). Human-curated provenance is what makes the
/// human-curated-wins rule (SPEC §7) recognizable without string-matching
/// scattered across call sites.
pub const HUMAN_CURATED_PROVENANCE: &str = "human-curated";

/// Errors minting a concept.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum MintError {
    /// The candidate failed [`crate::candidate::gate`] and cannot be minted.
    #[error("concept candidate is not eligible to mint: {0}")]
    Candidate(#[from] CandidateError),
    /// An existing concept was looked up under a DIFFERENT slug than the
    /// candidate derives — this would be a caller bug (looked up the wrong
    /// key), not a normal upsert path, so it is a hard error rather than a
    /// silent overwrite or a second node.
    #[error("existing concept slug {existing} does not match candidate slug {candidate}")]
    SlugMismatch {
        /// The slug of the concept the caller looked up.
        existing: ConceptSlug,
        /// The slug the candidate itself derives to.
        candidate: ConceptSlug,
    },
}

/// The outcome of [`upsert`]: either a brand-new physical concept node, or a
/// decision to link to the one that already exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MintDecision {
    /// No concept existed at this slug yet — mint the new physical node.
    Created(Concept),
    /// A concept already exists at this slug (SPEC §1.1.18: ONE global
    /// physical node per slug at corpus scope) — the caller must emit an
    /// `expresses` edge to the existing node, never create a duplicate.
    Expressed {
        /// The slug of the existing node this candidate should link to.
        slug: ConceptSlug,
    },
}

/// Decides whether a gated candidate creates a new physical concept node or
/// converges onto an existing one (SPEC §1.1.18/§4.10: "a second artifact
/// encountering an existing slug emits a concept-edge to the EXISTING node,
/// never a duplicate").
///
/// `existing` is the caller's storage lookup result for the candidate's
/// derived slug — this function makes no IO call itself, it only decides
/// what the caller should do with what it already found.
///
/// # Errors
/// - [`MintError::Candidate`] if the candidate fails [`crate::candidate::gate`].
/// - [`MintError::SlugMismatch`] if `existing` was looked up under a
///   different slug than the candidate derives (a caller bug, not a normal
///   upsert case).
pub fn upsert(
    existing: Option<&Concept>,
    candidate: ConceptCandidate,
) -> Result<MintDecision, MintError> {
    crate::candidate::gate(&candidate)?;
    let candidate_slug = candidate.slug();

    match existing {
        None => Ok(MintDecision::Created(Concept {
            slug: candidate_slug,
            summary: candidate.summary,
            domain: candidate.domain,
        })),
        Some(existing) if existing.slug == candidate_slug => Ok(MintDecision::Expressed {
            slug: existing.slug.clone(),
        }),
        Some(existing) => Err(MintError::SlugMismatch {
            existing: existing.slug.clone(),
            candidate: candidate_slug,
        }),
    }
}

/// The result of reconciling a candidate edge against an existing one via
/// [`mint_or_resolve`].
#[derive(Debug, Clone, PartialEq)]
pub struct MintedEdges {
    /// The edge that wins and should be persisted as canonical.
    pub canonical: Edge,
    /// When a human-curated edge already existed and the candidate lost,
    /// the candidate is not discarded outright — it is retained here as a
    /// lower-confidence secondary record (SPEC §7: "the LLM result [is]
    /// stored as a lower-confidence candidate", never silently dropped).
    pub demoted_candidate: Option<Edge>,
}

/// Reconciles an incoming candidate edge against an already-persisted edge
/// for the same `(from, to, kind)` pair, applying the human-curated-wins
/// rule (SPEC §7: "Human-curated override wins by default: confidence=1.0
/// is a ceiling; when re-review conflicts with an existing human-curated
/// edge, the human-curated edge is preserved and the LLM result stored as a
/// lower-confidence candidate").
///
/// When there is no existing edge, or the existing edge is not
/// human-curated, the candidate becomes canonical (a fresh mint, or a
/// re-review refresh) and there is no demoted record.
pub fn mint_or_resolve(existing: Option<Edge>, candidate: Edge) -> MintedEdges {
    match existing {
        None => MintedEdges {
            canonical: candidate,
            demoted_candidate: None,
        },
        Some(existing_edge) if existing_edge.algo_provenance == HUMAN_CURATED_PROVENANCE => {
            let demoted = demote_below(candidate, existing_edge.confidence);
            MintedEdges {
                canonical: existing_edge,
                demoted_candidate: Some(demoted),
            }
        }
        Some(_existing_edge) => MintedEdges {
            canonical: candidate,
            demoted_candidate: None,
        },
    }
}

/// Caps `edge.confidence` strictly below `ceiling` when it would otherwise
/// meet or exceed it, so a demoted candidate can never be mistaken for
/// having beaten (or tied) the human-curated edge it lost to.
fn demote_below(mut edge: Edge, ceiling: f32) -> Edge {
    const EPSILON: f32 = 0.01;
    if edge.confidence >= ceiling {
        edge.confidence = (ceiling - EPSILON).max(0.0);
        edge.confidence_tier = ConfidenceTier::Inferred;
    }
    edge
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, EdgeFamily, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::*;

    fn candidate() -> ConceptCandidate {
        ConceptCandidate {
            name: SmolStr::from("Binary Search"),
            summary: SmolStr::from("A search algorithm over sorted collections in O(log n)."),
            domain: SmolStr::from("rust-source"),
        }
    }

    fn existing_concept() -> Concept {
        Concept {
            slug: ConceptSlug::derive("Binary Search"),
            summary: SmolStr::from("A prior, already-summarized grounding."),
            domain: SmolStr::from("paper-pdf"),
        }
    }

    #[test]
    fn no_existing_concept_creates_a_new_one() {
        let decision = upsert(None, candidate()).unwrap();
        assert_eq!(
            decision,
            MintDecision::Created(Concept {
                slug: ConceptSlug::derive("Binary Search"),
                summary: candidate().summary,
                domain: candidate().domain,
            })
        );
    }

    #[test]
    fn second_artifact_at_same_slug_expresses_to_existing_never_duplicates() {
        // SPEC §1.1.18: the exact "one physical node per slug" contract.
        let decision = upsert(Some(&existing_concept()), candidate()).unwrap();
        assert_eq!(
            decision,
            MintDecision::Expressed {
                slug: ConceptSlug::derive("Binary Search"),
            }
        );
    }

    #[test]
    fn ungated_candidate_is_rejected_before_any_mint_decision() {
        let mut bad = candidate();
        bad.summary = SmolStr::default();
        let err = upsert(None, bad).unwrap_err();
        assert_eq!(err, MintError::Candidate(CandidateError::EmptySummary));
    }

    #[test]
    fn existing_looked_up_under_a_different_slug_is_a_hard_error() {
        let mut mismatched = existing_concept();
        mismatched.slug = ConceptSlug::derive("Quick Sort");
        let err = upsert(Some(&mismatched), candidate()).unwrap_err();
        assert_eq!(
            err,
            MintError::SlugMismatch {
                existing: ConceptSlug::derive("Quick Sort"),
                candidate: ConceptSlug::derive("Binary Search"),
            }
        );
    }

    fn edge(algo_provenance: &str, confidence: f32, tier: ConfidenceTier) -> Edge {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from("analogous-to")),
            scope: Scope::Corpus,
            algo_provenance: SmolStr::from(algo_provenance),
            confidence,
            confidence_tier: tier,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    #[test]
    fn no_existing_edge_the_candidate_becomes_canonical() {
        let candidate_edge = edge("llm-pairwise-analogy@v1", 0.85, ConfidenceTier::Inferred);
        let result = mint_or_resolve(None, candidate_edge.clone());
        assert_eq!(result.canonical, candidate_edge);
        assert_eq!(result.demoted_candidate, None);
    }

    #[test]
    fn non_human_curated_existing_edge_is_replaced_by_the_candidate() {
        let existing_edge = edge("llm-pairwise-analogy@v0", 0.6, ConfidenceTier::Inferred);
        let candidate_edge = edge("llm-pairwise-analogy@v1", 0.9, ConfidenceTier::Inferred);
        let result = mint_or_resolve(Some(existing_edge), candidate_edge.clone());
        assert_eq!(result.canonical, candidate_edge);
        assert_eq!(result.demoted_candidate, None);
    }

    #[test]
    fn human_curated_existing_edge_always_wins() {
        // SPEC §7: human-curated override wins by default.
        let human = edge(HUMAN_CURATED_PROVENANCE, 1.0, ConfidenceTier::Extracted);
        let candidate_edge = edge("llm-pairwise-analogy@v1", 0.95, ConfidenceTier::Inferred);
        let result = mint_or_resolve(Some(human.clone()), candidate_edge);

        assert_eq!(result.canonical, human);
        let demoted = result
            .demoted_candidate
            .expect("candidate retained, not dropped");
        assert!(
            demoted.confidence < human.confidence,
            "demoted candidate must be strictly below the human-curated ceiling"
        );
    }

    #[test]
    fn demoted_candidate_tying_the_ceiling_is_actually_capped_below_it() {
        // Regression test for the mutation-testing finding: a candidate
        // confidence of 0.95 against a 1.0 ceiling never exercises the
        // `>=` branch in `demote_below` (0.95 < 1.0 already satisfies the
        // "strictly below" assertion on unmodified input). 1.0 is the only
        // value that can tie the 1.0 ceiling (Edge::confidence is capped at
        // 1.0 by EdgeError::ConfidenceOutOfRange), so this test constructs
        // that exact tie and asserts the capping branch actually ran.
        let human = edge(HUMAN_CURATED_PROVENANCE, 1.0, ConfidenceTier::Extracted);
        let candidate_edge = edge("llm-pairwise-analogy@v1", 1.0, ConfidenceTier::Extracted);
        let result = mint_or_resolve(Some(human.clone()), candidate_edge.clone());

        assert_eq!(result.canonical, human);
        let demoted = result
            .demoted_candidate
            .expect("candidate retained, not dropped");
        assert!(
            demoted.confidence < human.confidence,
            "a candidate tying the human-curated ceiling must be capped strictly below it"
        );
        assert_ne!(
            demoted.confidence, candidate_edge.confidence,
            "demote_below must actually mutate a tying candidate's confidence"
        );
        assert_eq!(
            demoted.confidence_tier,
            ConfidenceTier::Inferred,
            "a capped demotion must also be re-tiered to Inferred, never left at the \
             candidate's original tier"
        );
    }

    #[test]
    fn demoted_candidate_confidence_already_below_ceiling_is_left_untouched() {
        let human = edge(HUMAN_CURATED_PROVENANCE, 1.0, ConfidenceTier::Extracted);
        let candidate_edge = edge("llm-pairwise-analogy@v1", 0.3, ConfidenceTier::Inferred);
        let result = mint_or_resolve(Some(human), candidate_edge.clone());
        assert_eq!(result.demoted_candidate, Some(candidate_edge));
    }
}
