//! Integration coverage against **real** scanner output.
//!
//! `crates/hylla-findings/src/sarif.rs`'s unit tests already exercise
//! `from_sarif`/`to_sarif` against a hand-authored, spec-shaped SARIF
//! sample. The acceptance spec additionally calls for "a real
//! OSV-Scanner/zizmor sample fixture" — actual tool output, not a shape we
//! invented — so this integration test loads the two fixtures captured
//! under `tests/fixtures/` (a real `osv-scanner` run over this repo's
//! `Cargo.lock`, and a real `zizmor` 1.26.1 run over this repo's
//! `.github/workflows/ci.yml`) and proves both the ingest (`from_sarif`)
//! and the `to_sarif` round trip
//! survive real-world SARIF, which is noisier than the SARIF 2.1.0 spec's
//! minimal shape (extra empty arrays, `-1` sentinel indices, `codeFlows`,
//! `partialFingerprints`, etc.).

use hylla_findings::{Finding, Severity, from_sarif, to_sarif};
use serde_sarif::sarif::Sarif;

/// Loads and parses a fixture file relative to this crate's `tests/`
/// directory.
fn load_fixture(name: &str) -> Sarif {
    let path = format!(
        "{}/tests/fixtures/{name}",
        std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package")
    );
    let bytes = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("fixture {path} must be readable: {err}"));
    serde_json::from_str(&bytes)
        .unwrap_or_else(|err| panic!("fixture {path} must be valid SARIF: {err}"))
}

/// A real `osv-scanner` run reports the one `RUSTSEC-2024-0436` advisory
/// against this repo's `Cargo.lock` as a single result with no line/column
/// (OSV-Scanner resolves findings to a whole lockfile entry, not a byte
/// range) — `from_sarif` must ingest it as one falsifiable [`Finding`].
#[test]
fn from_sarif_ingests_the_real_osv_scanner_fixture() {
    let sarif = load_fixture("osv_scanner_real.sarif.json");
    let findings = from_sarif(&sarif).expect("real osv-scanner output is falsifiable");

    assert_eq!(findings.len(), 1);
    let finding = &findings[0];
    assert_eq!(finding.tool_name, "osv-scanner");
    assert_eq!(finding.rule_id, "RUSTSEC-2024-0436");
    assert_eq!(finding.level, Severity::Warning);
    assert!(
        finding.reasons[0].contains("RUSTSEC-2024-0436"),
        "reason should name the advisory: {:?}",
        finding.reasons
    );
    let location = finding
        .source_location
        .as_ref()
        .expect("osv-scanner result carries a location");
    assert!(
        location.file_path.as_str().ends_with("Cargo.lock"),
        "unexpected file_path: {}",
        location.file_path
    );

    // Every finding ingested off real output must still satisfy the
    // falsifiability invariant this crate exists to enforce.
    for finding in &findings {
        finding
            .validate()
            .expect("every ingested finding must be falsifiable");
    }
}

/// A real `zizmor` 1.26.1 run over this repo's `ci.yml` reports seven
/// findings across three distinct rule kinds (`artipacked`,
/// `excessive-permissions`, `unpinned-uses`) at two severities
/// (`warning`/`error`) — a multi-result, multi-rule, multi-severity sample
/// richer than the single-result OSV fixture above.
#[test]
fn from_sarif_ingests_the_real_zizmor_fixture() {
    let sarif = load_fixture("zizmor_real.sarif.json");
    let findings = from_sarif(&sarif).expect("real zizmor output is falsifiable");

    assert_eq!(findings.len(), 7);
    assert!(findings.iter().all(|f| f.tool_name == "zizmor"));

    let rule_ids: Vec<&str> = findings.iter().map(|f| f.rule_id.as_str()).collect();
    assert!(rule_ids.contains(&"zizmor/artipacked"));
    assert!(rule_ids.contains(&"zizmor/excessive-permissions"));
    assert!(rule_ids.contains(&"zizmor/unpinned-uses"));
    // `unpinned-uses` fires once per unpinned `uses:` — five of the seven.
    assert_eq!(
        rule_ids
            .iter()
            .filter(|id| **id == "zizmor/unpinned-uses")
            .count(),
        5
    );

    // zizmor resolves every finding to a workflow file even without a
    // byte-precise region, so every location must still be present.
    for finding in &findings {
        finding
            .validate()
            .expect("every ingested finding must be falsifiable");
        let location = finding.source_location.as_ref().unwrap();
        assert!(
            location.file_path.as_str().ends_with(".yml"),
            "unexpected file_path: {}",
            location.file_path
        );
    }

    let severities: Vec<Severity> = findings.iter().map(|f| f.level).collect();
    assert!(severities.contains(&Severity::Warning));
    assert!(severities.contains(&Severity::Error));
    // No `note`-level results in this capture; the mix is warning + error.
    assert!(!severities.contains(&Severity::Note));
}

/// The round trip through `to_sarif`/`from_sarif` must be lossless for
/// findings that originated from real, noisy scanner output — not just the
/// minimal hand-authored SARIF the unit tests use. Re-serializing through
/// real JSON (not just the in-memory struct) proves the emitted SARIF is
/// itself well-formed.
#[test]
fn to_sarif_round_trips_real_fixture_findings() {
    let mut findings: Vec<Finding> = Vec::new();
    findings.extend(from_sarif(&load_fixture("osv_scanner_real.sarif.json")).unwrap());
    findings.extend(from_sarif(&load_fixture("zizmor_real.sarif.json")).unwrap());
    assert_eq!(findings.len(), 8);

    let sarif = to_sarif(&findings);
    let json = serde_json::to_string(&sarif).expect("re-serialized SARIF is valid JSON");
    let reparsed: Sarif = serde_json::from_str(&json).expect("re-serialized SARIF re-parses");

    let mut round_tripped = from_sarif(&reparsed).expect("round-tripped findings are falsifiable");

    // `to_sarif` groups findings into one run per tool, so ordering within
    // a tool is preserved but the two tools' findings interleave
    // differently than the flat `findings` vec above; sort both by
    // `(tool_name, rule_id)` before comparing so this asserts content
    // equality, not incidental ordering.
    let mut expected = findings.clone();
    let sort_key = |f: &Finding| (f.tool_name.clone(), f.rule_id.clone());
    expected.sort_by_key(sort_key);
    round_tripped.sort_by_key(sort_key);
    assert_eq!(round_tripped, expected);
}
