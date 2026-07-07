//! Enrichment state — the 6 flat `enrichment_*` predicates every enriched
//! node carries (SPEC §4.1.1, §6.3).
//!
//! Modeled as flat scalar fields on a struct, NOT a JSON blob: the Go MVP's
//! rejected `enrichment_metadata` JSON-blob predicate made these fields
//! unqueryable at the storage layer, which the rebuild explicitly reverses
//! (`docs/RUST_REWRITE_EVALUATION.md` "no bytes/blobs in the graph" rule
//! extended to "no opaque JSON blobs for queryable state" either).

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use time::OffsetDateTime;

/// Whether a node has been enriched, or was classified as ineligible for
/// enrichment (e.g. external/stdlib stub nodes, anonymous blocks).
///
/// Ineligible nodes are treated identically to `Enriched` for ready-queue
/// dispatch purposes (SPEC §7.1) — this enum exists so that equivalence is
/// an explicit, typed fact rather than a magic sentinel string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnrichmentStatus {
    /// A bottom-up summary has been submitted and accepted for this node.
    Enriched,
    /// This node is not a valid enrichment target (external/stdlib stub,
    /// anonymous block, etc.) — satisfies dependents' readiness the same way
    /// `Enriched` does.
    EnrichmentIneligible,
}

/// The 6 flat enrichment predicates carried on an enriched (or explicitly
/// ineligible) node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Enrichment {
    /// `<algo-name>@<semver>` (or `human-curated`) identifying what produced
    /// this summary — the same provenance discipline edges carry.
    pub algo_provenance: SmolStr,
    /// The prompt/algorithm version used, tracked separately from
    /// `algo_provenance`'s name component so a prompt bump is visible
    /// without changing the algorithm name.
    pub algo_version: SmolStr,
    /// Hot-path re-review trigger: true when this node's summary is stale
    /// relative to its content and due for re-review.
    pub review_due: bool,
    /// When this node's summary was last (re-)reviewed, if ever.
    pub last_reviewed_at: Option<OffsetDateTime>,
    /// Monotonic counter of how many review passes this node has been
    /// through — never reset, so it also reports total enrichment churn.
    pub review_pass: u32,
    /// Whether this node is enriched or was classified ineligible.
    pub status: EnrichmentStatus,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn enrichment_status_serializes_to_the_wire_predicate_values() {
        // `enrichment_status` on the wire is `enriched` | `enrichment_ineligible`.
        assert_eq!(
            serde_json::to_string(&EnrichmentStatus::Enriched).unwrap(),
            "\"enriched\""
        );
        assert_eq!(
            serde_json::to_string(&EnrichmentStatus::EnrichmentIneligible).unwrap(),
            "\"enrichment_ineligible\""
        );
    }

    #[test]
    fn enrichment_round_trips_through_serde() {
        let e = Enrichment {
            algo_provenance: SmolStr::from("summarize@0.1.0"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: Some(OffsetDateTime::UNIX_EPOCH),
            review_pass: 3,
            status: EnrichmentStatus::Enriched,
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: Enrichment = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn ineligible_status_is_distinct_from_enriched() {
        assert_ne!(
            EnrichmentStatus::Enriched,
            EnrichmentStatus::EnrichmentIneligible
        );
    }
}
