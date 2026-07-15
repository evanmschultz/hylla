//! Retraction Watch daily-CSV parser (PRIMARY source, SPEC.md:2488).
//!
//! The RW dataset ships as one wide CSV (headers verified against Crossref's
//! `api.labs.crossref.org/data/retractionwatch` distribution). Hylla reads only
//! the four columns needed to assert veracity — `OriginalPaperDOI` (the join
//! key: the paper whose veracity drops), `RetractionNature`, `RetractionDate`,
//! `RetractionDOI` (provenance). All other columns are ignored by header name.
//!
//! Fail-loud at every row: a malformed record names its 1-based line; an
//! unrecognized `RetractionNature` is a typed error, never a skipped or
//! defaulted row (a silently-dropped retraction leaves stale veracity).

use serde::Deserialize;

use super::{RetractionError, RetractionEvent, RetractionKind, RetractionSource, normalize_doi};

/// The four RW columns Hylla consumes, mapped by exact header name. Extra CSV
/// columns present in the real distribution (Title, Journal, Reason, …) are
/// ignored by the `csv` deserializer since they have no field here.
#[derive(Debug, Deserialize)]
struct RwRow {
    #[serde(rename = "OriginalPaperDOI")]
    original_paper_doi: String,
    #[serde(rename = "RetractionDOI")]
    retraction_doi: String,
    #[serde(rename = "RetractionNature")]
    nature: String,
    #[serde(rename = "RetractionDate")]
    date: String,
}

/// Parses a Retraction Watch CSV byte stream into typed events.
///
/// Header-driven (column order-independent). Each data row yields exactly one
/// [`RetractionEvent`] keyed on the ORIGINAL paper DOI. Rows whose
/// `OriginalPaperDOI` is a placeholder dash (`"unavailable"`/empty) are a
/// framing choice of the source — here they fail-loud as [`RetractionError::EmptyDoi`]
/// so the caller decides, rather than a silent skip.
///
/// The `RetractionDOI` column is captured only to keep the deserialize struct
/// honest to the real schema; it is not yet surfaced on the event (the veracity
/// writer keys on the original paper). Kept named to document the column
/// exists and is intentionally unused, not overlooked.
pub fn parse_csv<R: std::io::Read>(reader: R) -> Result<Vec<RetractionEvent>, RetractionError> {
    // `#`-comment skipping lets fixtures carry a reviewer-checkable provenance
    // header (OQ6) inline; the real RW distribution has no `#`-leading rows, so
    // enabling it is inert on production data.
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .comment(Some(b'#'))
        .from_reader(reader);
    let mut out = Vec::new();
    // Deserialize row-by-row so a malformed record names its own line instead
    // of aborting the batch anonymously. Line = data-index + 2 (header is
    // line 1; first data row is line 2). csv::Error also carries a position,
    // but the enumerate index is deterministic regardless of error kind.
    for (idx, result) in rdr.deserialize::<RwRow>().enumerate() {
        let line = idx as u64 + 2;
        let row = result.map_err(|source| RetractionError::CsvRow {
            record: line,
            source,
        })?;
        let _ = &row.retraction_doi; // provenance column; see fn doc.
        let doi = normalize_doi(&row.original_paper_doi)?;
        let kind = RetractionKind::from_rw_nature(&row.nature)?;
        let date = {
            let d = row.date.trim();
            if d.is_empty() {
                None
            } else {
                Some(d.to_string())
            }
        };
        out.push(RetractionEvent {
            doi,
            kind,
            source: RetractionSource::RetractionWatch,
            date,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // SYNTHETIC fixture: real RW column headers, INVENTED rows (OQ6 — the RW
    // dataset license is unresolved, so no dataset row is ever copied).
    const RW_SAMPLE: &str = include_str!("../../tests/fixtures/retraction/rw_sample.csv");
    const RW_MALFORMED: &str = include_str!("../../tests/fixtures/retraction/rw_malformed.csv");
    const RW_BAD_NATURE: &str = include_str!("../../tests/fixtures/retraction/rw_bad_nature.csv");

    #[test]
    fn parses_synthetic_rows_to_typed_events() {
        let events = parse_csv(RW_SAMPLE.as_bytes()).expect("well-formed CSV parses");
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].doi, "10.1234/synthetic.a");
        assert_eq!(events[0].kind, RetractionKind::Retracted);
        assert_eq!(events[0].source, RetractionSource::RetractionWatch);
        assert_eq!(events[0].date.as_deref(), Some("5/1/2020 0:00"));
        assert_eq!(events[1].kind, RetractionKind::Concern);
        assert_eq!(events[2].kind, RetractionKind::Reinstated);
        // DOI normalized (fixture row 3 uses a doi.org prefix + upper-case).
        assert_eq!(events[2].doi, "10.1234/synthetic.c");
    }

    #[test]
    fn malformed_row_reports_line_never_silent_skip() {
        // Fixture row 3 has too few columns for the record shape.
        let err = parse_csv(RW_MALFORMED.as_bytes()).unwrap_err();
        match err {
            RetractionError::CsvRow { record, .. } => assert!(record >= 3, "line {record}"),
            other => panic!("expected CsvRow, got {other:?}"),
        }
    }

    #[test]
    fn unknown_nature_is_fail_loud() {
        let err = parse_csv(RW_BAD_NATURE.as_bytes()).unwrap_err();
        assert!(matches!(
            err,
            RetractionError::UnrecognizedNature {
                origin: "retraction-watch",
                ..
            }
        ));
    }
}
