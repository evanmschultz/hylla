//! Candidate gating — rejects concept proposals that are not eligible to be
//! minted (SPEC §1.1.21, §4.10, §7).
//!
//! The killer feature's grounding requirement is that concept nodes carry
//! REAL summaries, not labels (`docs/RUST_REWRITE_EVALUATION.md` CHANGE:
//! "label-only-summary embeddings-as-verdict (degenerate)" is exactly the
//! baseline this gate exists to reject before a candidate ever reaches the
//! embeddings prefilter or the LLM judge). This module is pure validation —
//! no storage, no LLM — so `hylla-concept::mint` and the (future)
//! storage-backed submission handler can both call it before doing any IO.

use smol_str::SmolStr;
use thiserror::Error;

use crate::slug::ConceptSlug;

/// Errors rejecting a [`ConceptCandidate`] before it can be minted.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CandidateError {
    /// A concept must have a non-empty display name to derive a slug from.
    #[error("concept candidate name must not be empty")]
    EmptyName,
    /// The grounding requirement: a concept node must carry a real summary,
    /// not just its own label restated (SPEC-delta CHANGE, the exact
    /// degenerate baseline the analogy design forbids).
    #[error("concept candidate summary must not be empty")]
    EmptySummary,
    /// A summary that is (case-insensitively, whitespace-trimmed) identical
    /// to the candidate's own name is a label wearing a summary's clothes —
    /// rejected for the same reason as an empty summary.
    #[error("concept candidate summary must not merely restate its own name")]
    SummaryIsJustTheName,
    /// Every candidate must be attributed to the domain it was extracted
    /// from — analogy is only meaningful when two domains can be compared
    /// (SPEC §4.3.2).
    #[error("concept candidate domain must not be empty")]
    EmptyDomain,
    /// The raw `name` is non-empty, but `ConceptSlug::derive` strips every
    /// character that is not alphanumeric or whitespace — a name built
    /// entirely of punctuation/symbols (e.g. an operator-overload label like
    /// `->` or `==`) survives the [`CandidateError::EmptyName`] check yet
    /// derives to the EMPTY slug. Left unchecked, every such candidate would
    /// silently converge on ONE physical concept node under the empty slug,
    /// violating the one-node-per-slug invariant (SPEC §1.1.18) the mint
    /// path exists to guarantee.
    #[error("concept candidate name \"{0}\" derives to an empty or degenerate slug")]
    DegenerateSlug(SmolStr),
}

/// A proposed concept, not yet minted — the input to [`gate`] and, once
/// gated, to [`crate::mint::upsert`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptCandidate {
    /// The display name this candidate was extracted under; also the input
    /// to [`ConceptSlug::derive`].
    pub name: SmolStr,
    /// The grounded summary text — required, and must be more than the name
    /// restated (see [`CandidateError::SummaryIsJustTheName`]).
    pub summary: SmolStr,
    /// The domain this candidate was extracted from (e.g. `"rust-source"`).
    pub domain: SmolStr,
}

impl ConceptCandidate {
    /// Derives this candidate's [`ConceptSlug`] from its `name`.
    pub fn slug(&self) -> ConceptSlug {
        ConceptSlug::derive(&self.name)
    }
}

/// Validates a candidate is eligible to be minted, without touching storage
/// or an LLM. Checked in a fixed order so a caller with multiple violations
/// always sees the same first error, matching the workspace's deterministic-
/// validation convention (`hylla_model::node::NodeError` order).
pub fn gate(candidate: &ConceptCandidate) -> Result<(), CandidateError> {
    if candidate.name.trim().is_empty() {
        return Err(CandidateError::EmptyName);
    }
    if candidate.slug().as_str().is_empty() {
        return Err(CandidateError::DegenerateSlug(candidate.name.clone()));
    }
    if candidate.summary.trim().is_empty() {
        return Err(CandidateError::EmptySummary);
    }
    if candidate
        .summary
        .trim()
        .eq_ignore_ascii_case(candidate.name.trim())
    {
        return Err(CandidateError::SummaryIsJustTheName);
    }
    if candidate.domain.trim().is_empty() {
        return Err(CandidateError::EmptyDomain);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn candidate() -> ConceptCandidate {
        ConceptCandidate {
            name: SmolStr::from("Binary Search"),
            summary: SmolStr::from("A search algorithm over sorted collections in O(log n)."),
            domain: SmolStr::from("rust-source"),
        }
    }

    #[test]
    fn well_formed_candidate_passes_the_gate() {
        assert!(gate(&candidate()).is_ok());
    }

    #[test]
    fn empty_name_is_rejected() {
        let mut c = candidate();
        c.name = SmolStr::default();
        assert_eq!(gate(&c).unwrap_err(), CandidateError::EmptyName);
    }

    #[test]
    fn symbol_only_name_that_derives_to_an_empty_slug_is_rejected() {
        // "!!!" is non-empty pre-filter so it passes the raw EmptyName check,
        // but ConceptSlug::derive strips all non-alphanumeric/whitespace
        // characters, leaving an empty slug. Without this check, two
        // unrelated candidates named e.g. "!!!" and "@@@" would both mint to
        // the SAME empty-slug node — the exact failure §1.1.18 forbids.
        let mut c = candidate();
        c.name = SmolStr::from("!!!");
        assert_eq!(
            gate(&c).unwrap_err(),
            CandidateError::DegenerateSlug(SmolStr::from("!!!"))
        );
    }

    #[test]
    fn two_distinct_symbol_only_names_would_otherwise_collide_on_the_same_empty_slug() {
        // Concretely demonstrates the bug this gate prevents: without the
        // DegenerateSlug check, these two totally unrelated names collapse
        // to the identical empty slug.
        let a = ConceptCandidate {
            name: SmolStr::from("!!!"),
            ..candidate()
        };
        let b = ConceptCandidate {
            name: SmolStr::from("@@@"),
            ..candidate()
        };
        assert_eq!(a.slug(), b.slug());
        assert_eq!(a.slug().as_str(), "");
        assert!(gate(&a).is_err());
        assert!(gate(&b).is_err());
    }

    #[test]
    fn empty_summary_is_rejected() {
        let mut c = candidate();
        c.summary = SmolStr::default();
        assert_eq!(gate(&c).unwrap_err(), CandidateError::EmptySummary);
    }

    #[test]
    fn whitespace_only_summary_is_rejected() {
        let mut c = candidate();
        c.summary = SmolStr::from("   ");
        assert_eq!(gate(&c).unwrap_err(), CandidateError::EmptySummary);
    }

    #[test]
    fn summary_that_only_restates_the_name_is_rejected() {
        // This is the label-only-summary degenerate baseline the gate exists
        // to reject before the analogy pipeline ever sees the candidate.
        let mut c = candidate();
        c.summary = SmolStr::from("binary search");
        assert_eq!(gate(&c).unwrap_err(), CandidateError::SummaryIsJustTheName);
    }

    #[test]
    fn empty_domain_is_rejected() {
        let mut c = candidate();
        c.domain = SmolStr::default();
        assert_eq!(gate(&c).unwrap_err(), CandidateError::EmptyDomain);
    }

    #[test]
    fn slug_is_derived_from_name() {
        assert_eq!(candidate().slug().as_str(), "binary-search");
    }
}
