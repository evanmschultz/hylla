//! Concept minting: exact sense-targeted alias primitives, the legacy
//! slug-addressed upsert decision, and provenance-carrying edge minting with
//! the human-curated-wins rule (SPEC §4.1, §7; DL-116).
//!
//! Both halves are pure functions over already-looked-up state (`Option<T>`
//! for "does a node/edge already exist at this slug/pair"), never a storage
//! client — the actual lookup+write is the storage-backed submission
//! handler's job (a separate unit). Keeping this pure makes the decision
//! logic itself exhaustively testable without a database.

use hylla_model::{
    ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, Scope, Snapshot, SnapshotWindow,
};
use smol_str::SmolStr;
use thiserror::Error;

use crate::Concept;
use crate::candidate::{CandidateError, ConceptCandidate};
use crate::sense::{ConceptSenseId, ConceptSenseRef};
use crate::slug::ConceptSlug;

/// The reserved `algo_provenance` value marking a human-curated edge/concept
/// (SPEC §4.1: `algo_provenance` is `<algo-name>@<semver>` or
/// `human-curated`). Human-curated provenance is what makes the
/// human-curated-wins rule (SPEC §7) recognizable without string-matching
/// scattered across call sites.
pub const HUMAN_CURATED_PROVENANCE: &str = "human-curated";

/// The committed snapshot band every refine (E7a/§4.11.1(2)) window-close and
/// refine-opened row lands at — band 2 (`2 * SCALE`), STRICTLY forward of
/// [`CONCEPT_VERSION`](crate::handlers::submit) (band 1, `SCALE`). The forward
/// gap is load-bearing: time-travel reads see the pre-refine graph at band 1
/// and the post-refine (merged/split/repointed/pruned) graph at band 2, and
/// `SnapshotWindow::close` REQUIRES the close snapshot be strictly forward of a
/// concept row opened at `CONCEPT_VERSION`.
///
/// **BC1 (DL-18/DL-25): committed-band, never working-looking.** `2 * SCALE`
/// is committed-by-construction (`% SCALE == 0`, `is_working() == false`); a
/// working-looking band would let a GDD/reconcile residue sweep strand refine
/// output as abandoned working state — the identical rationale spelled out on
/// `CONCEPT_VERSION`. A raw literal (not `Snapshot::committed(2)`) because a
/// `const` needs a compile-time value and the band is FIXED — the fallible
/// constructor's negative/overflow arms are structurally unreachable here.
pub const REFINE_VERSION: Snapshot = Snapshot(2 * Snapshot::SCALE);

/// The `depends_on` relation verb a [`sense_alias_of_edge`] carries — the
/// graph-navigable projection of a `concept.ConceptAlias` redirect.
const ALIAS_OF: &str = "alias-of";

/// The provenance stamped on refine-minted alias nodes/edges — an `<algo>@<semver>`
/// token (never `human-curated`, so [`mint_or_resolve`] never treats a refine
/// alias as a human ceiling).
const REFINE_PROVENANCE: &str = "concept-refine@v1";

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
    /// An alias must redirect to a different exact sense.
    #[error("concept sense {sense_id} cannot alias itself")]
    AliasSelfTarget {
        /// The exact id used for both alias and canonical target.
        sense_id: ConceptSenseId,
    },
}

/// The outcome of the transitional legacy-slug [`upsert`]: either a brand-new
/// grandfathered concept node, or a decision to link to that exact node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MintDecision {
    /// No grandfathered concept existed at this slug — mint its exact node.
    Created(Concept),
    /// The grandfathered exact node already exists at this slug.
    Expressed {
        /// The slug of the existing node this candidate should link to.
        slug: ConceptSlug,
    },
}

/// Transitional legacy-id decision used by compatibility callers. Exact
/// selection and opaque homonym minting are planned by the storage-backed
/// submission handler.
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
pub(crate) fn upsert(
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

/// Builds one live corpus concept node at an already-validated exact sense id.
///
/// The caller chooses the exact identity and open lineage. The immutable name
/// and grounded summary come from the gated [`Concept`] rather than being
/// reconstructed from the id, which is essential for opaque homonym senses.
#[must_use]
pub(crate) fn concept_sense_node(
    sense_id: &ConceptSenseId,
    concept: &Concept,
    version_start: Snapshot,
) -> Node {
    Node {
        core: NodeCore {
            id: sense_id.as_node_id().clone(),
            scope: Scope::Corpus,
            kind: SmolStr::from("concept.Concept"),
            name: SmolStr::from(concept.slug.as_str()),
            locator: None,
            content: Some(concept.summary.to_string()),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(version_start),
        enrichment: None,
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

/// Builds a corpus-scope `concept.ConceptAlias` node targeting an exact sense.
///
/// `alias_id` is the exact id of the now-window-closed concept row, re-kinded
/// and opened at [`REFINE_VERSION`]. The slug is label material only and is
/// stored solely in `NodeCore.name`; authoritative `content` carries the exact
/// canonical target id. [`sense_alias_of_edge`] projects the same exact-id
/// redirect into the traversable graph.
pub fn concept_sense_alias_node(
    alias: &ConceptSenseRef,
    canonical_id: &ConceptSenseId,
) -> Result<Node, MintError> {
    reject_self_alias(alias.sense_id(), canonical_id)?;
    Ok(Node {
        core: NodeCore {
            id: alias.sense_id().as_node_id().clone(),
            scope: Scope::Corpus,
            kind: SmolStr::from("concept.ConceptAlias"),
            name: SmolStr::from(alias.slug().as_str()),
            locator: None,
            content: Some(canonical_id.as_str().to_owned()),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(REFINE_VERSION),
        enrichment: None,
    })
}

/// Transitional compatibility wrapper for pre-CS1 slug-addressed E7a callers.
///
/// Kept crate-private until CS1-D converts refine lowering to exact ids. Its
/// `content` deliberately remains the legacy canonical slug expected by the
/// old resolver; exact builders above always store the exact target id.
#[allow(dead_code)]
pub(crate) fn concept_alias_node(alias_slug: &ConceptSlug, canonical_slug: &ConceptSlug) -> Node {
    Node {
        core: NodeCore {
            id: ConceptSenseId::legacy(alias_slug)
                .expect("transitional E7a alias slug is derived and one-segment")
                .into_node_id(),
            scope: Scope::Corpus,
            kind: SmolStr::from("concept.ConceptAlias"),
            name: SmolStr::from(alias_slug.as_str()),
            locator: None,
            content: Some(canonical_slug.as_str().to_owned()),
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(REFINE_VERSION),
        enrichment: None,
    }
}

/// Builds the corpus-scope `alias-of` edge from one exact sense id to another.
///
/// Opened at [`REFINE_VERSION`] with `Inferred` refine provenance (never a
/// human ceiling).
pub fn sense_alias_of_edge(
    alias_id: &ConceptSenseId,
    canonical_id: &ConceptSenseId,
) -> Result<Edge, MintError> {
    reject_self_alias(alias_id, canonical_id)?;
    Ok(Edge {
        from: alias_id.as_node_id().clone(),
        to: canonical_id.as_node_id().clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from(ALIAS_OF)),
        scope: Scope::Corpus,
        algo_provenance: SmolStr::from(REFINE_PROVENANCE),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        version: SnapshotWindow::open(REFINE_VERSION),
    })
}

/// Transitional compatibility wrapper for pre-CS1 slug-addressed E7a callers.
///
/// Kept crate-private until CS1-D converts refine lowering to exact ids.
#[allow(dead_code)]
pub(crate) fn alias_of_edge(alias_slug: &ConceptSlug, canonical_slug: &ConceptSlug) -> Edge {
    Edge {
        from: ConceptSenseId::legacy(alias_slug)
            .expect("transitional E7a alias slug is derived and one-segment")
            .into_node_id(),
        to: ConceptSenseId::legacy(canonical_slug)
            .expect("transitional E7a canonical slug is derived and one-segment")
            .into_node_id(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from(ALIAS_OF)),
        scope: Scope::Corpus,
        algo_provenance: SmolStr::from(REFINE_PROVENANCE),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        version: SnapshotWindow::open(REFINE_VERSION),
    }
}

/// Redirects an exact sense id through an optional validated single-hop alias
/// target.
pub fn resolve_sense_through_alias(
    sense_id: &ConceptSenseId,
    alias_target: Option<&ConceptSenseId>,
) -> Result<ConceptSenseId, MintError> {
    if let Some(target) = alias_target {
        reject_self_alias(sense_id, target)?;
        Ok(target.clone())
    } else {
        Ok(sense_id.clone())
    }
}

/// Redirects a submitted `slug` onto its canonical concept when `slug` is an
/// alias (SPEC §4.10 node form): `alias_target` is the caller's looked-up
/// `alias-of` target for `slug` (the canonical slug its `concept.ConceptAlias`
/// row points at), or `None` when `slug` is itself canonical (no alias row).
///
/// Pure — like [`upsert`], it decides over already-looked-up state, never
/// touches storage. Single-hop by design, and that invariant is ESTABLISHED,
/// not merely assumed: [`crate::refine::RefineOp::Merge`] re-points every
/// pre-existing alias of the merged-away slug onto the survivor in the same
/// plan (`RefineContext::aliases` → `CloseAlias`/`OpenAlias`), so a chain
/// `a→b` then `b→c` collapses to `a→c` at merge time and no live alias ever
/// points at another alias — callers never need a transitive walk here.
#[allow(dead_code)]
pub(crate) fn resolve_through_alias(
    slug: &ConceptSlug,
    alias_target: Option<&ConceptSlug>,
) -> ConceptSlug {
    alias_target.cloned().unwrap_or_else(|| slug.clone())
}

fn reject_self_alias(
    alias_id: &ConceptSenseId,
    canonical_id: &ConceptSenseId,
) -> Result<(), MintError> {
    if alias_id == canonical_id {
        return Err(MintError::AliasSelfTarget {
            sense_id: alias_id.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, EdgeFamily, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
        Validate,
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

    fn live_sense_ref(sense_id: &ConceptSenseId, slug: &str) -> ConceptSenseRef {
        let node = Node {
            core: NodeCore {
                id: sense_id.as_node_id().clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(slug),
                locator: None,
                content: Some("grounded summary".to_owned()),
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        };
        ConceptSenseRef::from_node(&node).unwrap()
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
        // Transitional grandfathered-id convergence for compatibility callers.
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

    #[test]
    fn refine_band_is_strictly_forward_of_concept_version() {
        // Acceptance #6: refine rows must window-close/open forward of the band
        // concept nodes/edges were opened at, so time-travel separates the two
        // and `SnapshotWindow::close` accepts the close.
        use crate::handlers::submit::CONCEPT_VERSION;
        assert!(REFINE_VERSION.is_forward_from(CONCEPT_VERSION));
        assert!(
            REFINE_VERSION.is_committed(),
            "refine band must be committed"
        );
        assert_eq!(REFINE_VERSION.value(), 2 * Snapshot::SCALE);
        // A concept row opened at CONCEPT_VERSION closes cleanly at REFINE_VERSION.
        SnapshotWindow::open(CONCEPT_VERSION)
            .close(REFINE_VERSION)
            .expect("refine band closes a concept-band window");
    }

    #[test]
    fn resolve_through_alias_redirects_alias_onto_canonical() {
        // Acceptance #5: after a Merge(a -> b) leaves an alias, submitting `a`
        // resolves onto `b`; a non-alias slug resolves to itself.
        let a = ConceptSlug::derive("Binary Search");
        let b = ConceptSlug::derive("Bisection Method");
        assert_eq!(resolve_through_alias(&a, Some(&b)), b);
        assert_eq!(resolve_through_alias(&a, None), a);
    }

    #[test]
    fn exact_alias_resolution_never_reconstructs_identity_from_slug() {
        let alias = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
        )
        .unwrap();
        let canonical = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap(),
        )
        .unwrap();
        assert_eq!(
            resolve_sense_through_alias(&alias, Some(&canonical)),
            Ok(canonical)
        );
        assert_eq!(resolve_sense_through_alias(&alias, None), Ok(alias));
    }

    #[test]
    fn alias_node_preserves_opaque_source_id_and_persisted_slug() {
        let alias_id = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
        )
        .unwrap();
        let canonical_id = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap(),
        )
        .unwrap();
        let alias = live_sense_ref(&alias_id, "binary-search");
        let node = concept_sense_alias_node(&alias, &canonical_id).unwrap();
        assert_eq!(node.core.id, alias_id.clone().into_node_id());
        assert_eq!(node.core.kind.as_str(), "concept.ConceptAlias");
        assert_eq!(node.core.scope, Scope::Corpus);
        assert_eq!(node.core.name.as_str(), "binary-search");
        assert_eq!(node.core.content.as_deref(), Some(canonical_id.as_str()));
        assert_eq!(node.version.version_start, REFINE_VERSION);
        assert!(node.version.is_open());
        node.validate().expect("alias node validates");
    }

    #[test]
    fn alias_of_edge_projects_exact_alias_onto_exact_canonical() {
        let alias_id = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
        )
        .unwrap();
        let canonical_id = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000002").unwrap(),
        )
        .unwrap();
        let edge = sense_alias_of_edge(&alias_id, &canonical_id).unwrap();
        assert_eq!(edge.from, alias_id.into_node_id());
        assert_eq!(edge.to, canonical_id.into_node_id());
        assert_eq!(edge.edge_family, EdgeFamily::DependsOn);
        assert_eq!(edge.relation_kind.as_deref(), Some("alias-of"));
        assert_eq!(edge.version.version_start, REFINE_VERSION);
        // Refine provenance is an <algo>@<semver>, never the human ceiling.
        assert_ne!(edge.algo_provenance.as_str(), HUMAN_CURATED_PROVENANCE);
        edge.validate().expect("alias-of edge validates");
    }

    #[test]
    fn legacy_alias_wrappers_lower_slugs_to_grandfathered_exact_ids() {
        let alias = ConceptSlug::derive("Binary Search");
        let canonical = ConceptSlug::derive("Bisection Method");
        let alias_id = ConceptSenseId::legacy(&alias).unwrap();
        let canonical_id = ConceptSenseId::legacy(&canonical).unwrap();

        let node = concept_alias_node(&alias, &canonical);
        assert_eq!(node.core.id, alias_id.clone().into_node_id());
        assert_eq!(node.core.name.as_str(), alias.as_str());
        assert_eq!(node.core.content.as_deref(), Some(canonical.as_str()));

        let edge = alias_of_edge(&alias, &canonical);
        assert_eq!(edge.from, alias_id.into_node_id());
        assert_eq!(edge.to, canonical_id.into_node_id());
    }

    #[test]
    fn exact_alias_builders_reject_self_targets() {
        let sense_id = ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
        )
        .unwrap();
        let slug = ConceptSlug::derive("Binary Search");
        let alias = live_sense_ref(&sense_id, slug.as_str());
        let expected = || MintError::AliasSelfTarget {
            sense_id: sense_id.clone(),
        };

        assert_eq!(concept_sense_alias_node(&alias, &sense_id), Err(expected()));
        assert_eq!(sense_alias_of_edge(&sense_id, &sense_id), Err(expected()));
        assert_eq!(
            resolve_sense_through_alias(&sense_id, Some(&sense_id)),
            Err(expected())
        );
    }
}
