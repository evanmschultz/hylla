//! Enrichment state — the 6 flat `enrichment_*` predicates an enriched node
//! carries, plus the summary prose itself. What of their designed storage
//! shape is indexed today is stated below.
//!
//! Modeled as flat scalar fields on a struct, NOT a JSON blob: the Go MVP's
//! rejected `enrichment_metadata` JSON-blob predicate made these fields
//! unqueryable at the storage layer, which the rebuild explicitly reverses
//! (the "no bytes/blobs in the graph" rule extended to "no opaque JSON blobs
//! for queryable state" either). Concretely
//! reversed in the SQLite adapter: `status`, `review_due`, and `review_pass`
//! are promoted out of the stored `enrichment_json` blob into real
//! `nodes.enrichment_status`/`review_due`/`review_pass` columns, so
//! `WHERE enrichment_status = ?` filters at the storage layer instead of
//! forcing a full-table blob deserialize. The design gives every field Hylla
//! schedules on its OWN index; `enrichment_status` is the only one that
//! exists, so a `review_due` predicate still SCANS. The blob
//! remains the lossless source of truth for the whole struct on read; the
//! columns are a redundant, always-co-written query surface.
//!
//! `summary` carries the grounded prose text itself, beside the flat
//! `enrichment_*` fields. It is prose Hylla never filters on, so it stays in
//! the blob rather than earning a column. Without it, `hylla_submit_summary` had
//! nowhere to put the text an agent actually wrote, and
//! `hylla_enrichment_context` could report only THAT a child was summarized,
//! never WHAT it said — defeating the whole point of bottom-up grounding
//! (a parent's context pull needs its children's summary TEXT, not just a
//! boolean). Kept on `Enrichment` (not a bare field on `Node`) because a
//! summary is inherently part of the enrichment record's lifecycle: it does
//! not exist before enrichment, and is written together with
//! `review_pass`/`status`. A version holds one summary: a second submit for
//! the same version is refused, and a new summary comes only with a new
//! version. A summary carried onto a new version is marked `review_due`; it is
//! a placeholder, and that version takes exactly one new summary in its place.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use time::OffsetDateTime;

/// Whether a node has been enriched, or was classified as ineligible for
/// enrichment (e.g. external/stdlib stub nodes, anonymous blocks).
///
/// Ineligible nodes are treated identically to `Enriched` for ready-queue
/// dispatch purposes — this enum exists so that equivalence is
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
    /// Stale flag: true when the summary was carried onto this version from an
    /// earlier one and was not written for it: a refutation marks it so, and so
    /// does a GDD edit that changed the node's own bytes. Such a
    /// summary is a placeholder: exactly one submit replaces it and clears the
    /// flag, and after that the version holds its own summary.
    pub review_due: bool,
    /// When this node's summary was reviewed, if ever.
    pub last_reviewed_at: Option<OffsetDateTime>,
    /// How many review passes wrote this record. A submit writes one past the
    /// prior record's pass: 1 when the row had no record, more over an
    /// ineligible record or a carried, `review_due` summary. A stored row may hold a
    /// larger value from before that rule, and it is read as it is.
    pub review_pass: u32,
    /// Whether this node is enriched or was classified ineligible.
    pub status: EnrichmentStatus,
    /// The grounded summary prose itself, as accepted by
    /// `hylla_submit_summary`. Empty for an `EnrichmentIneligible` node
    /// (there is nothing to summarize a stub/anonymous-block node with).
    pub summary: String,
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
            summary: "This function parses the config file.".to_string(),
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: Enrichment = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn enrichment_summary_prose_survives_the_json_round_trip_verbatim() {
        // The load-bearing regression proof for the bug this field exists to
        // fix: the summary TEXT itself (not just the fact that a summary
        // exists) must be exactly recoverable after a storage round-trip.
        let prose = "Implements bottom-up recursive descent parsing for the \
                     grammar defined in section 3.";
        let e = Enrichment {
            algo_provenance: SmolStr::from("summarize@0.1.0"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: prose.to_string(),
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: Enrichment = serde_json::from_str(&json).unwrap();
        assert_eq!(back.summary, prose);
    }

    #[test]
    fn ineligible_status_is_distinct_from_enriched() {
        assert_ne!(
            EnrichmentStatus::Enriched,
            EnrichmentStatus::EnrichmentIneligible
        );
    }
}
