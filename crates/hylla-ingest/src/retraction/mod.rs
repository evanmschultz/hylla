//! Retraction-source clients + parsers backing the graph's `veracity` weight.
//!
//! `veracity` (SPEC §14.4) is a DURABLE external fact — a paper is retracted
//! only because an outside authority says so, keyed by DOI. This module is the
//! read side that fetches + parses those authorities; it does NOT touch the
//! graph or `veracity` itself (that write lands in Wt2c2 via `apply()`).
//!
//! Sources, in priority order (SPEC.md:2488-2489):
//! - [`rw_csv`] — Retraction Watch daily CSV (PRIMARY; broadest coverage).
//! - [`crossref`] — Crossref REST `update-to`/`updated-by` (PRIMARY REST leg).
//! - [`openalex`] — OpenAlex `is_retracted` (SECONDARY; ~7.5% RW-miss backfill).
//!
//! Every parse boundary is fail-loud: an unknown retraction-nature string is a
//! typed [`RetractionError::UnrecognizedNature`], NEVER coerced to a default
//! kind — a mis-mapped kind silently poisons `veracity`.

pub mod apply;
pub mod crossref;
pub mod openalex;
pub mod rw_csv;

use std::time::Duration;

use thiserror::Error;

/// Wall-clock ceiling for a whole retraction request (headers + body).
/// Retraction lookups are batch/background enrichment, never on a user's
/// interactive path — a generous-but-bounded ceiling beats an unbounded hang
/// (HYLLA.md §8: outbound clients ALWAYS set a timeout).
pub const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

/// TCP+TLS connect ceiling — fail fast on a dead host rather than burning the
/// full [`HTTP_TIMEOUT`] on connection setup alone.
pub const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Builds the shared retraction HTTP client with BOTH timeouts pinned.
///
/// Single builder so the [`crossref`] and [`openalex`] legs cannot drift on
/// timeout policy — both are constructed here, so both are bounded.
pub fn build_http_client() -> Result<reqwest::Client, RetractionError> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .user_agent("hylla-ingest-retraction/0.1 (+https://hylla.io)")
        .build()
        .map_err(RetractionError::Http)
}

/// The four retraction-lifecycle states Hylla tracks (SPEC §14.4 mapping:
/// Retraction→veracity 0, Concern→~0.5, Correction≈concern-tier, Reinstatement
/// →restore). The kind is source-agnostic; each source maps its own vocabulary
/// onto it via the `from_*` constructors so downstream veracity mapping (Wt2c2)
/// sees one closed set.
///
/// `Ord`/`Hash` are derived so the apply pipeline can group + dedup distinct
/// kinds per DOI (conflict detection) and use the enum's declaration order as
/// the FINAL, order-independent tiebreak when two same-DOI events share both
/// date and source (see `apply::select_winner`) — a deterministic total order,
/// never an input-order-dependent pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RetractionKind {
    /// Paper withdrawn from the record (RW "Retraction", Crossref
    /// retraction/partial_retraction/withdrawal/removal).
    Retracted,
    /// Post-publication correction (RW "Correction", Crossref
    /// correction/corrigendum/erratum/addendum).
    Corrected,
    /// Expression of concern — flagged, not withdrawn.
    Concern,
    /// Prior retraction/concern reversed; the paper is restored.
    Reinstated,
}

impl RetractionKind {
    /// Maps a Retraction Watch `RetractionNature` cell to a kind.
    ///
    /// Comparison is case-insensitive on the trimmed value (RW casing has
    /// historically wobbled: "Expression of concern" vs "Expression of
    /// Concern"). Unknown value = fail-loud [`RetractionError::UnrecognizedNature`],
    /// never a defaulted kind.
    pub fn from_rw_nature(raw: &str) -> Result<Self, RetractionError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "retraction" => Ok(Self::Retracted),
            "correction" => Ok(Self::Corrected),
            "expression of concern" => Ok(Self::Concern),
            "reinstatement" => Ok(Self::Reinstated),
            _ => Err(RetractionError::UnrecognizedNature {
                origin: "retraction-watch",
                value: raw.to_string(),
            }),
        }
    }

    /// Maps a Crossref `update-to`/`updated-by` `type` token to a kind.
    ///
    /// Crossref's update vocabulary is wider than our four states; the
    /// retraction-adjacent types collapse as documented. A token outside the
    /// mapped set is fail-loud, so a NEW Crossref update type surfaces as a
    /// finding instead of being silently dropped or defaulted.
    pub fn from_crossref_update_type(raw: &str) -> Result<Self, RetractionError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "retraction" | "partial_retraction" | "withdrawal" | "removal" => Ok(Self::Retracted),
            "correction" | "corrigendum" | "erratum" | "addendum" | "clarification" => {
                Ok(Self::Corrected)
            }
            "expression_of_concern" => Ok(Self::Concern),
            "reinstatement" => Ok(Self::Reinstated),
            _ => Err(RetractionError::UnrecognizedNature {
                origin: "crossref",
                value: raw.to_string(),
            }),
        }
    }

    /// The `depends_on` relation-verb this lifecycle state mints on the
    /// notice→paper edge (SPEC §14.4: `retracts|corrects|concern|reinstates`).
    /// Single source for the verb the apply pipeline stamps + the edge identity
    /// it de-dupes on.
    #[must_use]
    pub fn verb(self) -> &'static str {
        match self {
            Self::Retracted => "retracts",
            Self::Corrected => "corrects",
            Self::Concern => "concern",
            Self::Reinstated => "reinstates",
        }
    }

    /// The OPAQUE `fact_kind` token stored on the [`crate::retraction::apply`]
    /// external-fact evidence row — storage never interprets it (SPEC §14.4:
    /// the vocabulary is the ingest layer's concern).
    #[must_use]
    pub fn fact_token(self) -> &'static str {
        match self {
            Self::Retracted => "retracted",
            Self::Corrected => "corrected",
            Self::Concern => "concern",
            Self::Reinstated => "reinstated",
        }
    }
}

impl RetractionSource {
    /// The provenance token stored on the external-fact evidence row so a later
    /// audit can attribute the veracity signal to its authority.
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::RetractionWatch => "retraction-watch",
            Self::Crossref => "crossref",
            Self::OpenAlex => "openalex",
        }
    }
}

/// Which authority a [`RetractionEvent`] came from — provenance the veracity
/// write (Wt2c2) records so a later reinstatement/source disagreement is
/// resolvable to its origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetractionSource {
    /// Retraction Watch daily CSV.
    RetractionWatch,
    /// Crossref REST API.
    Crossref,
    /// OpenAlex REST API.
    OpenAlex,
}

/// One parsed retraction fact for a single paper DOI.
///
/// `date` is kept as the raw source string (not a parsed `Date`) on purpose:
/// the three sources emit three incompatible formats (RW `M/D/YYYY H:MM`,
/// Crossref `date-parts`, OpenAlex ISO-8601) and this module's job is faithful
/// capture, not normalization — the veracity writer decides how much of it it
/// needs. `None` = the source carried no date for this event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionEvent {
    /// Retracted paper DOI, normalized via [`normalize_doi`] (lowercased,
    /// bare — no `doi.org` prefix).
    pub doi: String,
    /// Lifecycle state this event asserts.
    pub kind: RetractionKind,
    /// Originating authority.
    pub source: RetractionSource,
    /// Raw source-supplied date, if any.
    pub date: Option<String>,
}

/// Normalizes a DOI to the bare, lowercased form used as the veracity join key.
///
/// Strips the common resolver prefixes and surrounding whitespace so the same
/// paper keys identically whether a source emits `https://doi.org/10.x/Y`,
/// `doi:10.x/y`, or `10.X/y`. Empty after stripping = [`RetractionError::EmptyDoi`];
/// an embedded ASCII control char (`0x00`-`0x1F`, `0x7F`) = fail-loud
/// [`RetractionError::ControlCharDoi`] (N2) — a hostile source line (embedded
/// newline / ANSI escape) must NEVER key a node-id segment or leak into a human
/// report line, so it is rejected here, not carried downstream as a bare key.
pub fn normalize_doi(raw: &str) -> Result<String, RetractionError> {
    // Lowercase BEFORE prefix-stripping (M5): the resolver prefixes are
    // ASCII-literal, so an UPPER/mixed-case resolver (`HTTPS://DOI.ORG/...`,
    // `DOI:...`) would otherwise slip past every `strip_prefix` and key as a
    // distinct DOI from its bare form. DOIs are case-insensitive, so lowering
    // first is lossless AND makes the strip case-robust. All four resolver host
    // spellings (`doi.org`/`dx.doi.org` × `http`/`https`) + the `doi:` scheme
    // collapse to one bare key.
    let lowered = raw.trim().to_ascii_lowercase();
    let bare = lowered
        .strip_prefix("https://doi.org/")
        .or_else(|| lowered.strip_prefix("http://doi.org/"))
        .or_else(|| lowered.strip_prefix("https://dx.doi.org/"))
        .or_else(|| lowered.strip_prefix("http://dx.doi.org/"))
        .or_else(|| lowered.strip_prefix("doi:"))
        .unwrap_or(&lowered)
        .trim();
    if bare.is_empty() {
        return Err(RetractionError::EmptyDoi);
    }
    // N2: reject an embedded ASCII control char (a trailing/leading one is already
    // trimmed; this catches a MID-DOI newline or ANSI escape). Left in, it would
    // taint a node-id segment and corrupt a terminal on the unmatched report line.
    // The error carries NO raw payload, so surfacing it can never re-inject the
    // control bytes into an operator's terminal.
    if bare.chars().any(|c| c.is_ascii_control()) {
        return Err(RetractionError::ControlCharDoi);
    }
    Ok(bare.to_string())
}

/// Errors from any retraction source client or parser.
///
/// Variants are branched by callers (unrecognized nature → surface a finding;
/// HTTP → retry/backoff), never string-matched.
#[derive(Debug, Error)]
pub enum RetractionError {
    /// CSV framing/IO failure at a specific record (1-based line if known).
    #[error("retraction CSV record {record}: {source}")]
    CsvRow {
        record: u64,
        #[source]
        source: csv::Error,
    },
    /// CSV header/structure failure not tied to one data row.
    #[error("retraction CSV: {0}")]
    Csv(#[source] csv::Error),
    /// A retraction-nature/update-type token no source mapping recognizes —
    /// fail-loud so veracity is never poisoned by a defaulted kind. `origin` =
    /// the source name (NOT `source`, which thiserror reserves for a nested
    /// error).
    #[error("unrecognized retraction nature from {origin}: {value:?}")]
    UnrecognizedNature { origin: &'static str, value: String },
    /// A required JSON field was absent from a response body.
    #[error("{context}: missing field {field:?}")]
    MissingField {
        context: &'static str,
        field: &'static str,
    },
    /// Response JSON failed to deserialize.
    #[error("retraction JSON parse: {0}")]
    Json(#[from] serde_json::Error),
    /// Outbound HTTP failure (connect/timeout/status).
    #[error("retraction HTTP: {0}")]
    Http(#[source] reqwest::Error),
    /// A DOI was empty after normalization.
    #[error("empty DOI")]
    EmptyDoi,
    /// A DOI carried an embedded ASCII control char (N2) — rejected so it never
    /// keys a node-id segment or corrupts a report line. Payload-free by design:
    /// the offending bytes are never echoed back.
    #[error("DOI contains a control character")]
    ControlCharDoi,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rw_nature_maps_case_insensitively() {
        assert_eq!(
            RetractionKind::from_rw_nature("Retraction").unwrap(),
            RetractionKind::Retracted
        );
        assert_eq!(
            RetractionKind::from_rw_nature("expression of CONCERN").unwrap(),
            RetractionKind::Concern
        );
        assert_eq!(
            RetractionKind::from_rw_nature(" Reinstatement ").unwrap(),
            RetractionKind::Reinstated
        );
    }

    #[test]
    fn rw_unknown_nature_is_fail_loud() {
        let err = RetractionKind::from_rw_nature("Banana").unwrap_err();
        match err {
            RetractionError::UnrecognizedNature { origin, value } => {
                assert_eq!(origin, "retraction-watch");
                assert_eq!(value, "Banana");
            }
            other => panic!("expected UnrecognizedNature, got {other:?}"),
        }
    }

    #[test]
    fn crossref_update_types_collapse() {
        assert_eq!(
            RetractionKind::from_crossref_update_type("partial_retraction").unwrap(),
            RetractionKind::Retracted
        );
        assert_eq!(
            RetractionKind::from_crossref_update_type("corrigendum").unwrap(),
            RetractionKind::Corrected
        );
        assert_eq!(
            RetractionKind::from_crossref_update_type("expression_of_concern").unwrap(),
            RetractionKind::Concern
        );
        assert!(RetractionKind::from_crossref_update_type("new_edition").is_err());
    }

    #[test]
    fn normalize_strips_prefixes_and_lowercases() {
        assert_eq!(
            normalize_doi("https://doi.org/10.1234/AbC").unwrap(),
            "10.1234/abc"
        );
        assert_eq!(normalize_doi(" doi:10.1/X ").unwrap(), "10.1/x");
        assert_eq!(normalize_doi("10.5/y").unwrap(), "10.5/y");
        assert!(matches!(
            normalize_doi("  https://doi.org/  ").unwrap_err(),
            RetractionError::EmptyDoi
        ));
    }

    /// N2: a DOI carrying an embedded ASCII control char (newline + ANSI escape)
    /// is rejected typed — never returned as a bare key that could taint a node-id
    /// segment or corrupt a terminal on the unmatched report line. The error is
    /// payload-free, so its Display never re-injects the control bytes.
    #[test]
    fn control_char_doi_is_rejected_and_report_clean() {
        let hostile = "10.1234/ab\n\x1b[31mcd";
        assert!(matches!(
            normalize_doi(hostile).unwrap_err(),
            RetractionError::ControlCharDoi
        ));
        // A bare ESC (ANSI escape lead) and a bare NUL are likewise rejected.
        assert!(matches!(
            normalize_doi("10.1/\x1b").unwrap_err(),
            RetractionError::ControlCharDoi
        ));
        assert!(matches!(
            normalize_doi("10.1/a\x00b").unwrap_err(),
            RetractionError::ControlCharDoi
        ));
        // Report line stays clean: the rendered error carries no control bytes.
        let rendered = RetractionError::ControlCharDoi.to_string();
        assert!(!rendered.chars().any(|c| c.is_ascii_control()));
    }

    /// M5: an UPPER-case resolver prefix normalizes to the SAME bare key as the
    /// lowercase bare DOI — the lowercase-before-strip fix (an event fetched as
    /// `HTTPS://DOI.ORG/10.1/X` must join a binding recorded as `10.1/x`).
    #[test]
    fn uppercase_resolver_prefix_normalizes_to_bare_key() {
        assert_eq!(normalize_doi("HTTPS://DOI.ORG/10.1/X").unwrap(), "10.1/x");
        assert_eq!(normalize_doi("HTTP://DX.DOI.ORG/10.2/Y").unwrap(), "10.2/y");
        assert_eq!(normalize_doi("DOI:10.3/Z").unwrap(), "10.3/z");
        // Same paper, three spellings ⇒ one key.
        assert_eq!(
            normalize_doi("https://dx.doi.org/10.1/x").unwrap(),
            normalize_doi("HTTPS://DOI.ORG/10.1/X").unwrap()
        );
    }

    #[test]
    fn http_client_builds_with_both_timeouts() {
        // reqwest::Client exposes no timeout getter; the assertion is that the
        // consts are non-zero and the client builds with them applied.
        assert!(HTTP_TIMEOUT > Duration::ZERO);
        assert!(HTTP_CONNECT_TIMEOUT > Duration::ZERO);
        assert!(HTTP_CONNECT_TIMEOUT < HTTP_TIMEOUT);
        build_http_client().expect("client builds with timeouts");
    }
}
