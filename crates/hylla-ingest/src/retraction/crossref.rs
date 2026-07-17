//! Crossref REST retraction leg (PRIMARY REST source, SPEC.md:2488-2489).
//!
//! Crossref surfaces Retraction Watch (and publisher) notices on a work via two
//! reciprocal arrays: `updated-by` (notices that update THIS work — e.g. a
//! retraction of it) and `update-to` (works THIS notice updates). Hylla mines
//! both so a lookup of either the paper OR its notice yields the paper-keyed
//! event the veracity writer needs.
//!
//! Every `type` token is mapped fail-loud via
//! [`RetractionKind::from_crossref_update_type`]; a missing `DOI`/`type` is a
//! typed [`RetractionError::MissingField`], never a silent skip.

use serde_json::Value;

use super::{
    RetractionError, RetractionEvent, RetractionKind, RetractionSource, build_http_client,
    normalize_doi,
};

/// Crossref REST base — the works endpoint. No trailing slash; the DOI is
/// appended with an explicit `/`.
pub const CROSSREF_WORKS_BASE: &str = "https://api.crossref.org/works";

/// The request URL for a single work's metadata.
///
/// The DOI is passed as-supplied (Crossref accepts un-encoded DOIs on the path);
/// callers hold a real DOI from the corpus, not user free-text.
pub fn work_url(doi: &str) -> String {
    format!("{CROSSREF_WORKS_BASE}/{doi}")
}

/// Fetches + parses one work's retraction updates from the live Crossref API.
///
/// Env-gated in tests (no network in the default suite). Uses the shared
/// timeout-bounded client ([`build_http_client`]).
pub async fn fetch_work(
    client: &reqwest::Client,
    doi: &str,
) -> Result<Vec<RetractionEvent>, RetractionError> {
    let body: Value = client
        .get(work_url(doi))
        .send()
        .await
        .map_err(RetractionError::Http)?
        .error_for_status()
        .map_err(RetractionError::Http)?
        .json()
        .await
        .map_err(RetractionError::Http)?;
    parse_work(&body)
}

/// Builds a timeout-bounded Crossref client. Thin alias over
/// [`build_http_client`] so each source exposes its own constructor (the
/// acceptance asserts BOTH source clients build with timeouts).
pub fn client() -> Result<reqwest::Client, RetractionError> {
    build_http_client()
}

/// Parses a Crossref `/works/{doi}` response body into retraction events.
///
/// Mines `message.updated-by` (events keyed on `message.DOI`) and
/// `message.update-to` (events keyed on each entry's own `DOI`). A response
/// with neither array yields an empty vec — a work with no notices is a valid,
/// non-error result.
pub fn parse_work(body: &Value) -> Result<Vec<RetractionEvent>, RetractionError> {
    let message = body.get("message").ok_or(RetractionError::MissingField {
        context: "crossref work",
        field: "message",
    })?;

    let mut out = Vec::new();

    // `updated-by`: the notices apply TO this work, so the event keys on this
    // work's own DOI.
    if let Some(entries) = message.get("updated-by").and_then(Value::as_array) {
        let self_doi =
            message
                .get("DOI")
                .and_then(Value::as_str)
                .ok_or(RetractionError::MissingField {
                    context: "crossref work with updated-by",
                    field: "DOI",
                })?;
        let self_doi = normalize_doi(self_doi)?;
        for entry in entries {
            let kind = kind_of(entry)?;
            out.push(RetractionEvent {
                doi: self_doi.clone(),
                kind,
                source: RetractionSource::Crossref,
                date: date_of(entry),
            });
        }
    }

    // `update-to`: THIS record updates other works; each event keys on the
    // updated (retracted) work's DOI carried in the entry.
    if let Some(entries) = message.get("update-to").and_then(Value::as_array) {
        for entry in entries {
            let target_doi =
                entry
                    .get("DOI")
                    .and_then(Value::as_str)
                    .ok_or(RetractionError::MissingField {
                        context: "crossref update-to entry",
                        field: "DOI",
                    })?;
            let kind = kind_of(entry)?;
            out.push(RetractionEvent {
                doi: normalize_doi(target_doi)?,
                kind,
                source: RetractionSource::Crossref,
                date: date_of(entry),
            });
        }
    }

    Ok(out)
}

/// Maps one update entry's `type` token to a kind, fail-loud on absent `type`.
fn kind_of(entry: &Value) -> Result<RetractionKind, RetractionError> {
    let ty = entry
        .get("type")
        .and_then(Value::as_str)
        .ok_or(RetractionError::MissingField {
            context: "crossref update entry",
            field: "type",
        })?;
    RetractionKind::from_crossref_update_type(ty)
}

/// Renders a Crossref `updated.date-parts` array (`[[YYYY,MM,DD]]`) as an
/// ISO-ish string, or `None` if absent/empty. Best-effort: partial parts
/// (year-only) render what is present rather than erroring — a date is
/// provenance, not the veracity key.
fn date_of(entry: &Value) -> Option<String> {
    let parts = entry
        .get("updated")
        .and_then(|u| u.get("date-parts"))
        .and_then(Value::as_array)?
        .first()
        .and_then(Value::as_array)?;
    let nums: Vec<i64> = parts.iter().filter_map(Value::as_i64).collect();
    match nums.as_slice() {
        [y] => Some(format!("{y:04}")),
        [y, m] => Some(format!("{y:04}-{m:02}")),
        [y, m, d] => Some(format!("{y:04}-{m:02}-{d:02}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real Crossref response SHAPE, synthetic DOIs/dates.
    const WORK_RETRACTED: &str =
        include_str!("../../tests/fixtures/retraction/crossref_updated_by.json");
    const WORK_UPDATE_TO: &str =
        include_str!("../../tests/fixtures/retraction/crossref_update_to.json");
    const WORK_UNKNOWN: &str =
        include_str!("../../tests/fixtures/retraction/crossref_unknown_type.json");
    const WORK_CLEAN: &str = include_str!("../../tests/fixtures/retraction/crossref_clean.json");

    #[test]
    fn parses_updated_by_keyed_on_self_doi() {
        let body: Value = serde_json::from_str(WORK_RETRACTED).unwrap();
        let events = parse_work(&body).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].doi, "10.1234/synthetic.paper");
        assert_eq!(events[0].kind, RetractionKind::Retracted);
        assert_eq!(events[0].source, RetractionSource::Crossref);
        assert_eq!(events[0].date.as_deref(), Some("2021-03-04"));
    }

    #[test]
    fn parses_update_to_keyed_on_target_doi() {
        let body: Value = serde_json::from_str(WORK_UPDATE_TO).unwrap();
        let events = parse_work(&body).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].doi, "10.1234/synthetic.original");
        assert_eq!(events[0].kind, RetractionKind::Concern);
    }

    #[test]
    fn unknown_update_type_is_fail_loud() {
        let body: Value = serde_json::from_str(WORK_UNKNOWN).unwrap();
        let err = parse_work(&body).unwrap_err();
        assert!(matches!(
            err,
            RetractionError::UnrecognizedNature {
                origin: "crossref",
                ..
            }
        ));
    }

    #[test]
    fn clean_work_yields_no_events() {
        let body: Value = serde_json::from_str(WORK_CLEAN).unwrap();
        assert!(parse_work(&body).unwrap().is_empty());
    }

    #[test]
    fn missing_message_is_fail_loud() {
        let body: Value = serde_json::json!({"status": "ok"});
        assert!(matches!(
            parse_work(&body).unwrap_err(),
            RetractionError::MissingField {
                field: "message",
                ..
            }
        ));
    }

    #[test]
    fn client_builds_with_timeouts() {
        client().expect("crossref client builds");
    }

    /// Live Crossref hit — the opt-in network tier. `#[ignore]` IS the SKIP
    /// mechanism (workspace convention, matches `live_query_doi_env_gated`): a
    /// bare `cargo nextest run` reports it SKIPPED (never a false PASS via an
    /// eprintln early-return), and a deliberate run that forgot the env var fails
    /// LOUD on the assert rather than silently no-op'ing. DOI = a real known
    /// retraction (Wakefield 1998, Lancet).
    #[tokio::test]
    #[ignore = "hits live Crossref; set HYLLA_RETRACTION_LIVE=1 to run"]
    async fn live_crossref_fetch() {
        assert_eq!(
            std::env::var("HYLLA_RETRACTION_LIVE").as_deref(),
            Ok("1"),
            "HYLLA_RETRACTION_LIVE=1 must be set to run the live Crossref tier"
        );
        let c = client().unwrap();
        let events = fetch_work(&c, "10.1016/S0140-6736(97)11096-0")
            .await
            .unwrap();
        assert!(events.iter().any(|e| e.kind == RetractionKind::Retracted));
    }
}
