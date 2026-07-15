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

use std::fmt;

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

use crate::ids::NodeId;
use crate::node::Validate;
use crate::scope::Scope;
use crate::snapshot::SnapshotWindow;

/// Structural edge-table family discriminator (SPEC §4.1:672, §6.7:1513).
///
/// Every edge carries exactly one family — the single physical edge table's
/// primary discriminator. `relation_kind` (the dependency verb) is populated
/// ONLY on [`EdgeFamily::DependsOn`] rows and is `None` on the other two
/// (§4.1:673 — relation_kind refines `depends_on` only). Family-conditional
/// validation lives in [`Edge::validate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeFamily {
    /// Structural containment (package→file, `doc.Doc`→`doc.Section`).
    /// `relation_kind` is always `None`.
    Contains,
    /// Dependency/reference relationship refined by a `relation_kind` verb
    /// (`imports`, `calls`, `cites`, `analogous-to`, …). `relation_kind` is
    /// always `Some`.
    DependsOn,
    /// Value-definition edge (a symbol defines a constant/enum value).
    /// `relation_kind` is always `None`.
    DefinesValueOf,
}

impl EdgeFamily {
    /// Stable storage/wire token (`contains` / `depends_on` /
    /// `defines_value_of`) — matches the §6.7:1513 family names and the
    /// serde `snake_case` rename, so JSON and SQL agree byte-for-byte.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            EdgeFamily::Contains => "contains",
            EdgeFamily::DependsOn => "depends_on",
            EdgeFamily::DefinesValueOf => "defines_value_of",
        }
    }

    /// Parses a storage/wire token back into a family — inverse of
    /// [`Self::as_str`]. Unknown tokens return `None` (caller fails loud).
    #[must_use]
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "contains" => Some(EdgeFamily::Contains),
            "depends_on" => Some(EdgeFamily::DependsOn),
            "defines_value_of" => Some(EdgeFamily::DefinesValueOf),
            _ => None,
        }
    }

    /// Whether an edge of this family carries a `relation_kind` verb — `true`
    /// only for [`EdgeFamily::DependsOn`] (§4.1:673).
    #[must_use]
    pub fn carries_relation_kind(&self) -> bool {
        // Explicit per-family arms (no wildcard): a future 4th family fails to
        // compile here until its relation_kind stance is spelled out.
        match self {
            EdgeFamily::DependsOn => true,
            EdgeFamily::Contains | EdgeFamily::DefinesValueOf => false,
        }
    }
}

impl fmt::Display for EdgeFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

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
    /// A [`EdgeFamily::DependsOn`] edge MUST name its dependency verb; the
    /// `relation_kind` refines `depends_on` rows (SPEC §4.1:673, §2.10:298).
    #[error("depends_on edge requires a non-empty relation_kind")]
    RelationKindRequired,
    /// `relation_kind` was `Some` but empty on a `depends_on` edge — empty is
    /// never a valid verb (family-conditional, not unconditional non-empty).
    #[error("edge relation_kind must not be empty")]
    EmptyRelationKind,
    /// `relation_kind` was set on a non-`depends_on` family — it is `NULL` on
    /// `contains` / `defines_value_of` rows (SPEC §4.1:673).
    #[error("{family} edge must not carry a relation_kind")]
    RelationKindForbidden {
        /// The offending non-`depends_on` family.
        family: EdgeFamily,
    },
    /// Every edge must declare what produced it — `<algo>@<semver>` or
    /// `human-curated` (SPEC §4.1).
    #[error("edge algo_provenance must not be empty")]
    EmptyAlgoProvenance,
    /// `confidence` is defined on `[0.0, 1.0]`; `1.0` is the human-curated
    /// ceiling (SPEC §7).
    #[error("edge confidence must be within [0.0, 1.0], got {value}")]
    ConfidenceOutOfRange { value: f32 },
    /// `veracity`, when present, is a durable external-fact weight on
    /// `[0.0, 1.0]` (weighted-graph ruling; DL-33 OQ1) — mirrors
    /// `ConfidenceOutOfRange`. `None` (no external fact) always valid;
    /// out-of-band `Some` fails loud.
    #[error("edge veracity must be within [0.0, 1.0], got {value}")]
    VeracityOutOfRange { value: f32 },
}

/// A directed, provenance-carrying relationship between two nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    /// Source node.
    pub from: NodeId,
    /// Target node.
    pub to: NodeId,
    /// Structural edge-table family — the primary discriminator (§4.1:672).
    pub edge_family: EdgeFamily,
    /// Dependency verb refining `depends_on` rows (e.g. `imports`, `calls`,
    /// `analogous-to`); `None` on `contains` / `defines_value_of` (§4.1:673).
    /// Invariant enforced in [`Edge::validate`]: `Some` iff
    /// `edge_family == DependsOn`.
    pub relation_kind: Option<SmolStr>,
    /// Where this edge lives: one artifact, or corpus-wide (concept edges).
    pub scope: Scope,
    /// `<algo-name>@<semver>` or `human-curated` — what produced this edge.
    pub algo_provenance: SmolStr,
    /// Confidence in `[0.0, 1.0]`; `1.0` is the human-curated ceiling.
    pub confidence: f32,
    /// Coarse trust bucket derived from how the edge was sourced.
    pub confidence_tier: ConfidenceTier,
    /// Durable external-fact weight in `[0.0, 1.0]` (weighted-graph ruling
    /// 2026-07-12; DL-33 OQ2) — `veracity` ≠ `confidence`. Field exists NOW
    /// so the storage column + wire shape are fixed, but STAYS `None`: no
    /// production path writes `Some` on edges until EG1 (eval-gated TrustRank,
    /// DEFERRED.md). `None` = no external fact asserted. Validated in
    /// `[0.0, 1.0]` fail-loud; `#[serde(default)]` keeps pre-veracity JSON
    /// deserializing to `None`.
    #[serde(default)]
    pub veracity: Option<f32>,
    /// The `(version_start, version_end)` lineage window this edge is valid
    /// for.
    pub version: SnapshotWindow,
}

impl Edge {
    /// The semantic relation name for display/grouping: the `relation_kind`
    /// verb when present, else the family token. Lets callers that only need
    /// a human-facing label stay agnostic to the family/verb split.
    #[must_use]
    pub fn label(&self) -> &str {
        self.relation_kind
            .as_deref()
            .unwrap_or_else(|| self.edge_family.as_str())
    }
}

impl Validate for Edge {
    type Error = EdgeError;

    fn validate(&self) -> Result<(), EdgeError> {
        // Family-conditional: relation_kind is Some(non-empty) IFF DependsOn
        // (§4.1:673, §2.10:298) — both directions fail loud.
        // Explicit per-family arms (no wildcard): a future 4th family fails to
        // compile until its relation_kind stance is spelled out here.
        match (self.edge_family, self.relation_kind.as_deref()) {
            (EdgeFamily::DependsOn, None) => return Err(EdgeError::RelationKindRequired),
            (EdgeFamily::DependsOn, Some("")) => return Err(EdgeError::EmptyRelationKind),
            (EdgeFamily::DependsOn, Some(_)) => {}
            (family @ (EdgeFamily::Contains | EdgeFamily::DefinesValueOf), Some(_)) => {
                return Err(EdgeError::RelationKindForbidden { family });
            }
            (EdgeFamily::Contains | EdgeFamily::DefinesValueOf, None) => {}
        }
        if self.algo_provenance.is_empty() {
            return Err(EdgeError::EmptyAlgoProvenance);
        }
        if !(0.0..=1.0).contains(&self.confidence) {
            return Err(EdgeError::ConfidenceOutOfRange {
                value: self.confidence,
            });
        }
        if let Some(v) = self.veracity
            && !(0.0..=1.0).contains(&v)
        {
            return Err(EdgeError::VeracityOutOfRange { value: v });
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
    use crate::snapshot::Snapshot;

    fn edge() -> Edge {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from("imports")),
            scope: Scope::Artifact(artifact),
            algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    #[test]
    fn well_formed_edge_validates() {
        assert!(edge().validate().is_ok());
    }

    #[test]
    fn contains_family_with_no_relation_kind_validates() {
        let mut e = edge();
        e.edge_family = EdgeFamily::Contains;
        e.relation_kind = None;
        assert!(e.validate().is_ok());
    }

    #[test]
    fn depends_on_without_relation_kind_is_rejected() {
        let mut e = edge();
        e.relation_kind = None;
        assert_eq!(e.validate().unwrap_err(), EdgeError::RelationKindRequired);
    }

    #[test]
    fn depends_on_empty_relation_kind_is_rejected() {
        let mut e = edge();
        e.relation_kind = Some(SmolStr::default());
        assert_eq!(e.validate().unwrap_err(), EdgeError::EmptyRelationKind);
    }

    #[test]
    fn relation_kind_on_contains_is_rejected() {
        let mut e = edge();
        e.edge_family = EdgeFamily::Contains;
        e.relation_kind = Some(SmolStr::from("imports"));
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::RelationKindForbidden {
                family: EdgeFamily::Contains
            }
        );
    }

    #[test]
    fn label_prefers_relation_kind_then_family() {
        let mut e = edge();
        assert_eq!(e.label(), "imports");
        e.edge_family = EdgeFamily::Contains;
        e.relation_kind = None;
        assert_eq!(e.label(), "contains");
    }

    #[test]
    fn edge_family_tokens_round_trip() {
        for f in [
            EdgeFamily::Contains,
            EdgeFamily::DependsOn,
            EdgeFamily::DefinesValueOf,
        ] {
            assert_eq!(EdgeFamily::from_token(f.as_str()), Some(f));
        }
        assert_eq!(EdgeFamily::from_token("bogus"), None);
    }

    #[test]
    fn edge_family_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&EdgeFamily::DependsOn).unwrap(),
            "\"depends_on\""
        );
        assert_eq!(
            serde_json::to_string(&EdgeFamily::DefinesValueOf).unwrap(),
            "\"defines_value_of\""
        );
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
    fn veracity_none_is_valid_and_defaults_from_legacy_json() {
        let e = edge();
        assert_eq!(e.veracity, None);
        assert!(e.validate().is_ok());
        // Field absent in pre-veracity JSON must default to None. Remove the
        // field from the parsed object (field-order independent) rather than
        // string-replacing a specific serialization.
        let mut value = serde_json::to_value(&e).expect("serialize");
        value
            .as_object_mut()
            .expect("edge serializes to a JSON object")
            .remove("veracity")
            .expect("current serialization carries the veracity field");
        assert!(
            value.get("veracity").is_none(),
            "legacy JSON omits the field"
        );
        let back: Edge = serde_json::from_value(value).expect("legacy edge JSON");
        assert_eq!(back.veracity, None);
    }

    #[test]
    fn veracity_boundary_values_are_accepted() {
        let mut e = edge();
        e.veracity = Some(0.0);
        assert!(e.validate().is_ok());
        e.veracity = Some(1.0);
        assert!(e.validate().is_ok());
    }

    #[test]
    fn veracity_out_of_range_is_rejected_both_ends() {
        let mut e = edge();
        e.veracity = Some(1.5);
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::VeracityOutOfRange { value: 1.5 }
        );
        e.veracity = Some(-0.1);
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::VeracityOutOfRange { value: -0.1 }
        );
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
