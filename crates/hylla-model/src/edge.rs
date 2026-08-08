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

use crate::ModelError;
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

    /// SINGLE-SOURCE the family/relation_kind conditional invariant: `Some`
    /// (non-empty) IFF [`DependsOn`](EdgeFamily::DependsOn) (§4.1:673,
    /// §2.10:298). Both [`Edge::validate`] (add path) and the `remove_edge` GDD
    /// leg gate through here so an invalid tuple fails loud with the SAME typed
    /// [`EdgeError`] BEFORE any storage read — never masked as a downstream
    /// `NotFound`. Explicit per-family arms (no wildcard): a future 4th family
    /// fails to compile until its stance is spelled out.
    pub fn validate_relation_kind(self, relation_kind: Option<&str>) -> Result<(), EdgeError> {
        match (self, relation_kind) {
            (EdgeFamily::DependsOn, None) => Err(EdgeError::RelationKindRequired),
            (EdgeFamily::DependsOn, Some("")) => Err(EdgeError::EmptyRelationKind),
            (EdgeFamily::DependsOn, Some(_)) => Ok(()),
            (family @ (EdgeFamily::Contains | EdgeFamily::DefinesValueOf), Some(_)) => {
                Err(EdgeError::RelationKindForbidden { family })
            }
            (EdgeFamily::Contains | EdgeFamily::DefinesValueOf, None) => Ok(()),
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
    /// Propagated from the edge's [`SnapshotWindow`] — a negative
    /// `version_start` or a non-forward closed window, caught at the write
    /// boundary (rides [`crate::ChangeSet::validate`]). See
    /// [`SnapshotWindow::validate`].
    #[error("edge version window invalid: {0}")]
    InvalidWindow(#[from] ModelError),
    /// The edge's declared [`Scope::Artifact`] ref carries an empty
    /// `artifact_id` or `branch` — the struct-literal / serde bypass of
    /// [`crate::ArtifactRef::new`]'s guard. Distinct from the AF8 EXCLUSION on
    /// edge ENDPOINTS (see the [`Edge`] type doc): endpoints legitimately cross
    /// scopes, but the edge's OWN scope ref must still name a real
    /// `(artifact_id, branch)`. Carries the
    /// [`ArtifactRef::validate`](crate::ArtifactRef::validate) [`ModelError`];
    /// NOT `#[from]` — that impl is [`Self::InvalidWindow`]'s.
    #[error("edge scope invalid: {0}")]
    InvalidScope(ModelError),
    /// `from == to`. Rejected by family, EXCEPT `depends_on`/`calls` (a symbol
    /// legitimately calls itself — recursion). The carve-out is VERB-scoped,
    /// not family-scoped: other `depends_on` verbs (`imports`, `cites`,
    /// `analogous-to`, …) self-referencing are still nonsensical and rejected.
    /// Closes F1's self-loop arm: a slug-collapsed `analogous-to` edge landing
    /// A→A when two distinct senses wrongly resolved to one slug.
    #[error(
        "{family} edge {node} is a self-loop (relation_kind={relation_kind:?}); only \
         depends_on/calls may self-loop"
    )]
    SelfLoop {
        /// The offending edge's family.
        family: EdgeFamily,
        /// The offending edge's relation_kind, if any.
        relation_kind: Option<SmolStr>,
        /// The shared `from`/`to` node.
        node: NodeId,
    },
}

/// A directed, provenance-carrying relationship between two nodes.
///
/// AF8 NOTE: edges are DELIBERATELY excluded from the id↔scope coherence check
/// [`crate::NodeCore::validate`] enforces on nodes. No sound edge-endpoint
/// invariant exists — an `expresses` edge is artifact-scoped with a CORPUS `to`
/// (`submit.rs`), cross-artifact `link_corpus` and analogy edges legitimately
/// span scopes, and shadow copy/merge re-brand endpoint ids. The escaping
/// mismatched-id class stays AF8-routed at the NODE level; an edge's endpoints
/// are validated for existence at the storage layer, not for scope-prefix
/// coherence here.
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
        // Scope-ref non-emptiness: the edge's OWN scope must name a real
        // `(artifact_id, branch)`. Endpoints stay AF8-EXCLUDED (type doc), but a
        // `pub`-field / serde-built empty scope ref bypasses `ArtifactRef::new`
        // and would otherwise ride `apply` — fail loud here.
        if let Scope::Artifact(a) = &self.scope {
            a.validate().map_err(EdgeError::InvalidScope)?;
        }
        // Family-conditional: relation_kind is Some(non-empty) IFF DependsOn
        // (§4.1:673, §2.10:298) — single-sourced with the remove_edge GDD leg.
        self.edge_family
            .validate_relation_kind(self.relation_kind.as_deref())?;
        // Placement here is a PRECEDENCE choice, not a type-level necessity:
        // validate_relation_kind produces no refined type this guard depends
        // on, and the match below classifies (family, relation_kind) on its
        // own. Ordering fixes error PRECEDENCE only — RelationKind* errors win
        // over SelfLoop, and SelfLoop wins over the value-range checks below.
        if self.from == self.to {
            match (self.edge_family, self.relation_kind.as_deref()) {
                (EdgeFamily::DependsOn, Some("calls")) => {}
                (EdgeFamily::DependsOn, _)
                | (EdgeFamily::Contains | EdgeFamily::DefinesValueOf, _) => {
                    return Err(EdgeError::SelfLoop {
                        family: self.edge_family,
                        relation_kind: self.relation_kind.clone(),
                        node: self.from.clone(),
                    });
                }
            }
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
        // Window validity (negative start / non-forward close) rides here so a
        // struct-literal/serde-built Edge cannot land an invalid window through
        // ChangeSet::validate. ModelError → EdgeError::InvalidWindow via `#[from]`.
        self.version.validate()?;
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
    fn depends_on_calls_self_loop_is_allowed() {
        // The carve-out: recursion is a legitimate depends_on/calls self-edge.
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::from("calls"));
        assert!(e.validate().is_ok());
    }

    #[test]
    fn depends_on_non_calls_self_loop_is_rejected() {
        // "analogous-to" is the F1 case: a slug-collapsed concept edge landing
        // A->A when two distinct senses wrongly resolved to one slug.
        for verb in ["analogous-to", "imports", "cites", "expresses"] {
            let mut e = edge();
            e.to = e.from.clone();
            e.relation_kind = Some(SmolStr::from(verb));
            assert_eq!(
                e.validate().unwrap_err(),
                EdgeError::SelfLoop {
                    family: EdgeFamily::DependsOn,
                    relation_kind: Some(SmolStr::from(verb)),
                    node: e.from.clone(),
                },
                "verb={verb}"
            );
        }
    }

    #[test]
    fn contains_self_loop_is_rejected() {
        let mut e = edge();
        e.edge_family = EdgeFamily::Contains;
        e.relation_kind = None;
        e.to = e.from.clone();
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::Contains,
                relation_kind: None,
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn defines_value_of_self_loop_is_rejected() {
        let mut e = edge();
        e.edge_family = EdgeFamily::DefinesValueOf;
        e.relation_kind = None;
        e.to = e.from.clone();
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::DefinesValueOf,
                relation_kind: None,
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn self_loop_near_miss_verbs_are_still_rejected() {
        // Kills a case-insensitive / trimmed / prefix-matched "calls" check
        // that would otherwise wrongly allow these through.
        for verb in ["Calls", "calls ", "call"] {
            let mut e = edge();
            e.to = e.from.clone();
            e.relation_kind = Some(SmolStr::from(verb));
            assert_eq!(
                e.validate().unwrap_err(),
                EdgeError::SelfLoop {
                    family: EdgeFamily::DependsOn,
                    relation_kind: Some(SmolStr::from(verb)),
                    node: e.from.clone(),
                },
                "verb={verb:?}"
            );
        }
    }

    #[test]
    fn self_loop_precedence_over_confidence_range() {
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::from("imports"));
        e.confidence = 1.5;
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("imports")),
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn self_loop_precedence_over_empty_algo_provenance() {
        // Locks the SelfLoop > EmptyAlgoProvenance precedence arm (previously
        // untested — a falsification lens showed moving the self-loop guard
        // after the algo_provenance check would still pass all prior tests).
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::from("imports"));
        e.algo_provenance = SmolStr::default();
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("imports")),
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn self_loop_precedence_over_veracity_range() {
        // Locks the SelfLoop > VeracityOutOfRange precedence arm.
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::from("imports"));
        e.veracity = Some(1.5);
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("imports")),
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn self_loop_precedence_over_invalid_window() {
        // Locks the SelfLoop > InvalidWindow precedence arm.
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::from("imports"));
        e.version = SnapshotWindow {
            version_start: Snapshot::new(5),
            version_end: Some(Snapshot::new(3)),
        };
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::SelfLoop {
                family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("imports")),
                node: e.from.clone(),
            }
        );
    }

    #[test]
    fn invalid_scope_wins_over_self_loop() {
        // The OTHER precedence direction: InvalidScope is checked before the
        // self-loop guard, so it wins even on an otherwise self-loop edge.
        let mut e = edge();
        e.to = e.from.clone();
        e.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::default(),
            branch: SmolStr::from("main"),
        });
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::InvalidScope(crate::ModelError::EmptyArtifactId)
        );
    }

    #[test]
    fn depends_on_self_loop_without_relation_kind_still_reports_relation_kind_required() {
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = None;
        assert_eq!(e.validate().unwrap_err(), EdgeError::RelationKindRequired);
    }

    #[test]
    fn depends_on_self_loop_with_empty_relation_kind_still_reports_empty_relation_kind() {
        let mut e = edge();
        e.to = e.from.clone();
        e.relation_kind = Some(SmolStr::default());
        assert_eq!(e.validate().unwrap_err(), EdgeError::EmptyRelationKind);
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
    fn edge_validate_rejects_backward_window() {
        // Struct-literal Edge with a backward-closed window: fields fine, window
        // not — Edge::validate surfaces InvalidWindow. Previously validated Ok.
        let mut e = edge();
        e.version = SnapshotWindow {
            version_start: Snapshot::new(5),
            version_end: Some(Snapshot::new(3)),
        };
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::InvalidWindow(crate::ModelError::NonForwardVersion { start: 5, end: 3 })
        );
    }

    #[test]
    fn edge_validate_rejects_negative_window_start() {
        let mut e = edge();
        e.version = SnapshotWindow {
            version_start: Snapshot::new(-1),
            version_end: None,
        };
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::InvalidWindow(crate::ModelError::NegativeSnapshot { value: -1 })
        );
    }

    #[test]
    fn edge_cross_scope_endpoints_are_not_af8_checked() {
        // The `expresses` shape: artifact scope, corpus-namespace `to` endpoint.
        // Edges are AF8-EXCLUDED, so this validates Ok — locking that edges never
        // grow an id↔scope endpoint check.
        let mut e = edge();
        e.to = NodeIdBuilder::new(&crate::corpus_concept_namespace())
            .segment("binary-search")
            .build();
        assert!(e.validate().is_ok());
    }

    #[test]
    fn edge_empty_scope_artifact_id_is_rejected() {
        // The edge's OWN scope ref (not its endpoints) must be non-empty; a
        // `pub`-field bypass of `ArtifactRef::new` fails loud at validate.
        let mut e = edge();
        e.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::default(),
            branch: SmolStr::from("main"),
        });
        assert_eq!(
            e.validate().unwrap_err(),
            EdgeError::InvalidScope(crate::ModelError::EmptyArtifactId)
        );
    }

    #[test]
    fn edge_empty_scope_branch_from_serde_is_rejected() {
        // serde `new`-bypass: an empty-branch scope ref parses, then fails loud.
        let e = edge();
        let mut value = serde_json::to_value(&e).expect("serialize");
        value["scope"]["Artifact"]["branch"] = serde_json::Value::String(String::new());
        let back: Edge = serde_json::from_value(value).expect("parses");
        assert_eq!(
            back.validate().unwrap_err(),
            EdgeError::InvalidScope(crate::ModelError::EmptyBranch)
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
