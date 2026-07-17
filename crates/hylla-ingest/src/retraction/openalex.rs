//! OpenAlex retraction leg (SECONDARY source, SPEC.md:2489).
//!
//! OpenAlex exposes a single boolean `is_retracted` per work — coarser than
//! Crossref/RW (no concern/correction distinction), but it catches the ~7.5% of
//! retractions RW misses (arxiv:2403.13339). A `true` yields one
//! [`RetractionKind::Retracted`] event; `false` yields none.

use serde::Deserialize;

use super::{
    RetractionError, RetractionEvent, RetractionKind, RetractionSource, build_http_client,
    normalize_doi,
};

/// OpenAlex works base. A DOI is looked up as `works/doi:{doi}`.
pub const OPENALEX_WORKS_BASE: &str = "https://api.openalex.org/works";

/// The DOI-lookup URL for a work.
pub fn work_url(doi: &str) -> String {
    format!("{OPENALEX_WORKS_BASE}/doi:{doi}")
}

/// The subset of an OpenAlex work Hylla reads: the retraction flag, the DOI it
/// belongs to, and the publication date (event provenance). Other fields are
/// ignored (serde drops unmatched JSON keys).
#[derive(Debug, Deserialize)]
struct OpenAlexWork {
    doi: Option<String>,
    is_retracted: Option<bool>,
    publication_date: Option<String>,
}

/// Builds a timeout-bounded OpenAlex client (thin alias over
/// [`build_http_client`]; each source exposes its own constructor).
pub fn client() -> Result<reqwest::Client, RetractionError> {
    build_http_client()
}

/// Fetches + parses one work's retraction flag from the live OpenAlex API.
/// Env-gated in tests. `doi` doubles as the event key when the response omits
/// its own `doi` field.
pub async fn fetch_work(
    client: &reqwest::Client,
    doi: &str,
) -> Result<Vec<RetractionEvent>, RetractionError> {
    let body = client
        .get(work_url(doi))
        .send()
        .await
        .map_err(RetractionError::Http)?
        .error_for_status()
        .map_err(RetractionError::Http)?
        .text()
        .await
        .map_err(RetractionError::Http)?;
    parse_work(&body, doi)
}

/// Parses an OpenAlex work JSON body into events.
///
/// `fallback_doi` (the DOI queried) keys the event when the body's own `doi`
/// field is absent — OpenAlex sometimes returns a null `doi`. `is_retracted`
/// absent is treated as `false` (the flag is only ever set when true in
/// practice), so an un-flagged work yields no event rather than an error.
pub fn parse_work(body: &str, fallback_doi: &str) -> Result<Vec<RetractionEvent>, RetractionError> {
    let work: OpenAlexWork = serde_json::from_str(body)?;
    if work.is_retracted != Some(true) {
        return Ok(Vec::new());
    }
    let doi = match work.doi.as_deref() {
        Some(d) => normalize_doi(d)?,
        None => normalize_doi(fallback_doi)?,
    };
    Ok(vec![RetractionEvent {
        doi,
        kind: RetractionKind::Retracted,
        source: RetractionSource::OpenAlex,
        date: work.publication_date,
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real OpenAlex work SHAPE, synthetic DOIs.
    const RETRACTED: &str = include_str!("../../tests/fixtures/retraction/openalex_retracted.json");
    const CLEAN: &str = include_str!("../../tests/fixtures/retraction/openalex_clean.json");

    #[test]
    fn retracted_flag_yields_event() {
        let events = parse_work(RETRACTED, "10.1234/fallback").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].doi, "10.1234/synthetic.oa");
        assert_eq!(events[0].kind, RetractionKind::Retracted);
        assert_eq!(events[0].source, RetractionSource::OpenAlex);
        assert_eq!(events[0].date.as_deref(), Some("2019-05-01"));
    }

    #[test]
    fn clean_work_yields_no_events() {
        assert!(parse_work(CLEAN, "10.1234/fallback").unwrap().is_empty());
    }

    #[test]
    fn null_doi_falls_back_to_query_doi() {
        let body = r#"{"doi":null,"is_retracted":true,"publication_date":null}"#;
        let events = parse_work(body, "https://doi.org/10.9/Fallback").unwrap();
        assert_eq!(events[0].doi, "10.9/fallback");
        assert_eq!(events[0].date, None);
    }

    #[test]
    fn client_builds_with_timeouts() {
        client().expect("openalex client builds");
    }

    /// Live OpenAlex hit — the opt-in network tier. `#[ignore]` IS the SKIP
    /// mechanism (workspace convention, matches `live_query_doi_env_gated`): a
    /// bare `cargo nextest run` reports it SKIPPED (never a false PASS via an
    /// eprintln early-return), and a deliberate run that forgot the env var fails
    /// LOUD on the assert rather than silently no-op'ing. DOI = a real known
    /// retraction.
    #[tokio::test]
    #[ignore = "hits live OpenAlex; set HYLLA_RETRACTION_LIVE=1 to run"]
    async fn live_openalex_fetch() {
        assert_eq!(
            std::env::var("HYLLA_RETRACTION_LIVE").as_deref(),
            Ok("1"),
            "HYLLA_RETRACTION_LIVE=1 must be set to run the live OpenAlex tier"
        );
        let c = client().unwrap();
        let events = fetch_work(&c, "10.1016/S0140-6736(97)11096-0")
            .await
            .unwrap();
        assert!(events.iter().all(|e| e.kind == RetractionKind::Retracted));
    }
}
