//! `Edge` — a directed graph relationship carrying full provenance (SPEC
//! §4.1, §6.7.8).
//!
//! Every edge is tagged with WHERE it came from (`algo_provenance`), HOW SURE
//! we are (`confidence`), and a coarse trust bucket (`confidence_tier`) so a
//! consumer can filter/rank without re-deriving trust from provenance
//! strings. `confidence_tier` mirrors the GDD drift-sourcing taxonomy:
//! `EXTRACTED` (tree-sitter structural or LSP-semantic — exact, high-trust),
//! `INFERRED` (LLM/heuristic — used when no LSP or crossing a code↔non-code
//! boundary), `AMBIGUOUS` (multiple unresolved candidates).

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

use crate::ids::NodeId;
use crate::node::Validate;
use crate::scope::Scope;
use crate::version::VersionWindow;

/// Coarse trust bucket for how an edge was sourced (SPEC §6.7.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfidenceTier {
    /// Tree-sitter structural fact or LSP-semantic resolution — exact,
    /// high-trust.
    Extracted,
    /// LLM/heuristic judgment — used when no LSP is available or the edge
    /// crosses a code↔non-code boundary.
    Inferred,
    /// Multiple candidates were plausible and could not be resolved to one;
    /// never auto-rewritten, flagged for review.
    Ambiguous,
}

/// Errors validating an [`Edge`].
#[derive(Debug, Error, PartialEq)]
pub enum EdgeError {
    /// `kind` names the relationship (e.g. `imports`, `analogous-to`).
    #[error("edge kind must not be empty")]
    EmptyKind,
    /// Every edge must declare what produced it — `<algo>@<semver>` or
    /// `human-curated` (SPEC §4.1).
    #[error("edge algo_provenance must not be empty")]
    EmptyAlgoProvenance,
    /// `confidence` is defined on `[0.0, 1.0]`; `1.0` is the human-curated
    /// ceiling (SPEC §7).
    #[error("edge confidence must be within [0.0, 1.0], got {value}")]
    ConfidenceOutOfRange { value: f32 },
}

/// A directed, provenance-carrying relationship between two nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    /// Source node.
    pub from: NodeId,
    /// Target node.
    pub to: NodeId,
    /// Relationship kind (e.g. `imports`, `contains`, `analogous-to`).
    pub kind: SmolStr,
    /// Where this edge lives: one artifact, or corpus-wide (concept edges).
    pub scope: Scope,
    /// `<algo-name>@<semver>` or `human-curated` — what produced this edge.
    pub algo_provenance: SmolStr,
    /// Confidence in `[0.0, 1.0]`; `1.0` is the human-curated ceiling.
    pub confidence: f32,
    /// Coarse trust bucket derived from how the edge was sourced.
    pub confidence_tier: ConfidenceTier,
    /// The `(version_start, version_end)` lineage window this edge is valid
    /// for.
    pub version: VersionWindow,
}

impl Validate for Edge {
    type Error = EdgeError;

    fn validate(&self) -> Result<(), EdgeError> {
        if self.kind.is_empty() {
            return Err(EdgeError::EmptyKind);
        }
        if self.algo_provenance.is_empty() {
            return Err(EdgeError::EmptyAlgoProvenance);
        }
        if !(0.0..=1.0).contains(&self.confidence) {
            return Err(EdgeError::ConfidenceOutOfRange {
                value: self.confidence,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;
    use crate::version::Version;

    fn edge() -> Edge {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        Edge {
            from,
            to,
            kind: SmolStr::from("imports"),
            scope: Scope::Artifact(artifact),
            algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(1)),
        }
    }

    #[test]
    fn well_formed_edge_validates() {
        assert!(edge().validate().is_ok());
    }

    #[test]
    fn empty_kind_is_rejected() {
        let mut e = edge();
        e.kind = SmolStr::default();
        assert_eq!(e.validate().unwrap_err(), EdgeError::EmptyKind);
    }

    #[test]
    fn empty_algo_provenance_is_rejected() {
        let mut e = edge();
        e.algo_provenance = SmolStr::default();
        assert_eq!(e.validate().unwrap_err(), EdgeError::EmptyAlgoProvenance);
    }

    #[test]
    fn confidence_above_one_is_rejected() {
        let mut e = edge();
        e.confidence = 1.5;
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::ConfidenceOutOfRange { value: 1.5 }
        );
    }

    #[test]
    fn confidence_below_zero_is_rejected() {
        let mut e = edge();
        e.confidence = -0.1;
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::ConfidenceOutOfRange { value: -0.1 }
        );
    }

    #[test]
    fn confidence_boundary_values_are_accepted() {
        let mut e = edge();
        e.confidence = 0.0;
        assert!(e.validate().is_ok());
        e.confidence = 1.0;
        assert!(e.validate().is_ok());
    }

    #[test]
    fn confidence_tiers_serialize_screaming_snake_case() {
        assert_eq!(
            serde_json::to_string(&ConfidenceTier::Extracted).unwrap(),
            "\"EXTRACTED\""
        );
        assert_eq!(
            serde_json::to_string(&ConfidenceTier::Inferred).unwrap(),
            "\"INFERRED\""
        );
        assert_eq!(
            serde_json::to_string(&ConfidenceTier::Ambiguous).unwrap(),
            "\"AMBIGUOUS\""
        );
    }
}
