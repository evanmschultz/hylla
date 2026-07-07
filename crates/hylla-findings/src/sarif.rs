//! SARIF 2.1.0 interchange for [`Finding`].
//!
//! External scanners (OSV-Scanner, zizmor, hadolint, Trivy, ...) all emit
//! SARIF, so this is the ONE conversion boundary `hylla-checks`' SARIF
//! ingest (SPEC Wave 5 U5.5) needs: [`from_sarif`] turns a scanner's log into
//! Hylla [`Finding`]s, and [`to_sarif`] is the inverse, kept so a set of
//! Hylla findings can be re-exported as a standard SARIF log (e.g. for a CI
//! annotation step) without a second, drifting serialization path.

use std::collections::BTreeMap;

use serde_sarif::sarif::{
    ArtifactLocation, Location, Message, PhysicalLocation, Region, Result as SarifResult,
    ResultLevel, Run, Sarif, Tool, ToolComponent,
};
use thiserror::Error;

use crate::finding::{Finding, FindingError, Severity, SourceLocation};

/// The SARIF version string this crate reads and writes exclusively (SPEC:
/// "SARIF 2.1.0 interchange").
const SARIF_VERSION: &str = "2.1.0";

/// Errors converting between SARIF and [`Finding`].
///
/// Typed (never string-matched) per the workspace error policy: a caller
/// driving a SARIF ingest pipeline branches on *which* required field a
/// malformed scanner result was missing.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SarifError {
    /// SARIF makes `result.ruleId` optional, but a finding with no rule
    /// identity can't be deduplicated or looked up by the checks it JOINs
    /// against — Hylla requires it.
    #[error("SARIF result is missing ruleId")]
    MissingRuleId,
    /// A SARIF location was present but its `physicalLocation.artifactLocation.uri`
    /// was not — Hylla can't anchor the finding to a file without it.
    #[error("SARIF result's location is missing an artifactLocation.uri")]
    MissingArtifactUri,
    /// The candidate finding built from this SARIF result failed
    /// [`Finding::validate`] (e.g. no message text, so zero reasons — or no
    /// locations at all, so no source location).
    #[error("SARIF result did not produce a falsifiable finding: {0}")]
    InvalidFinding(#[from] FindingError),
}

/// Converts SARIF's four-value [`ResultLevel`] to Hylla's [`Severity`].
///
/// A SARIF result with no `level` at all defaults to `warning` per the SARIF
/// 2.1.0 spec (§3.27.10: "If a result does not have a `level` property, ...
/// the default value 'warning' SHALL be used"), so the omitted case is
/// mapped the same way here rather than treated as `None`.
fn level_to_severity(level: Option<&ResultLevel>) -> Severity {
    match level {
        None => Severity::Warning,
        Some(ResultLevel::None) => Severity::None,
        Some(ResultLevel::Note) => Severity::Note,
        Some(ResultLevel::Warning) => Severity::Warning,
        Some(ResultLevel::Error) => Severity::Error,
    }
}

/// Converts Hylla's [`Severity`] to SARIF's [`ResultLevel`] — the exact
/// inverse of [`level_to_severity`]'s non-`None` arms, so a round trip
/// through `to_sarif`/`from_sarif` preserves the severity.
fn severity_to_level(severity: Severity) -> ResultLevel {
    match severity {
        Severity::None => ResultLevel::None,
        Severity::Note => ResultLevel::Note,
        Severity::Warning => ResultLevel::Warning,
        Severity::Error => ResultLevel::Error,
    }
}

/// Builds one [`Finding`] from one SARIF `result`, given the tool name of
/// the `run` it came from.
fn result_to_finding(tool_name: &str, result: &SarifResult) -> Result<Finding, SarifError> {
    let rule_id = result.rule_id.clone().ok_or(SarifError::MissingRuleId)?;

    // A multi-line message becomes multiple falsifiable reasons rather than
    // one opaque blob; an absent/blank message yields zero reasons, which
    // `Finding::validate` will reject below.
    let reasons: Vec<String> = result
        .message
        .text
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();

    // Only the first location is taken — SARIF allows several when a single
    // problem spans multiple sites, but Hylla's JOIN anchors a finding to
    // one graph node; a richer multi-location JOIN is a fast-follow, not
    // this crate's job.
    let source_location = result
        .locations
        .as_deref()
        .and_then(|locations| locations.first())
        .map(location_to_source_location)
        .transpose()?;

    let finding = Finding {
        tool_name: tool_name.to_string(),
        rule_id,
        level: level_to_severity(result.level.as_ref()),
        reasons,
        source_location,
    };
    finding.validate()?;
    Ok(finding)
}

/// Extracts a [`SourceLocation`] from a SARIF [`Location`]'s physical
/// location, failing loud if the artifact URI (the file path) is absent —
/// there is no meaningful default for "which file".
fn location_to_source_location(location: &Location) -> Result<SourceLocation, SarifError> {
    let physical = location.physical_location.as_ref();
    let uri = physical
        .and_then(|p| p.artifact_location.as_ref())
        .and_then(|a| a.uri.as_ref())
        .ok_or(SarifError::MissingArtifactUri)?;
    let region = physical.and_then(|p| p.region.as_ref());
    Ok(SourceLocation {
        file_path: uri.into(),
        start_line: region
            .and_then(|r| r.start_line)
            .and_then(|line| u32::try_from(line).ok()),
        start_column: region
            .and_then(|r| r.start_column)
            .and_then(|col| u32::try_from(col).ok()),
    })
}

/// Parses a full SARIF log into the [`Finding`]s it carries.
///
/// Iterates every run and every result, so a multi-tool SARIF log (several
/// `runs`, one per tool) yields findings tagged with each result's own
/// `run.tool.driver.name` — this is the "SARIF ingest lands external
/// findings on graph nodes" primitive `hylla-checks` builds on.
pub fn from_sarif(sarif: &Sarif) -> Result<Vec<Finding>, SarifError> {
    let mut findings = Vec::new();
    for run in &sarif.runs {
        let tool_name = run.tool.driver.name.as_str();
        for result in run.results.iter().flatten() {
            findings.push(result_to_finding(tool_name, result)?);
        }
    }
    Ok(findings)
}

/// Builds a [`Finding`] into a SARIF `result`.
fn finding_to_result(finding: &Finding) -> SarifResult {
    let locations = finding.source_location.as_ref().map(|loc| {
        let region = Region {
            start_line: loc.start_line.map(i64::from),
            start_column: loc.start_column.map(i64::from),
            ..Default::default()
        };
        let artifact_location = ArtifactLocation {
            uri: Some(loc.file_path.as_str().to_string()),
            ..Default::default()
        };
        let physical_location = PhysicalLocation {
            artifact_location: Some(artifact_location),
            region: Some(region),
            ..Default::default()
        };
        vec![Location {
            physical_location: Some(physical_location),
            ..Default::default()
        }]
    });

    let message = Message {
        text: Some(finding.reasons.join("\n")),
        ..Default::default()
    };

    SarifResult::builder()
        .message(message)
        .rule_id(finding.rule_id.clone())
        .level(severity_to_level(finding.level))
        .locations(locations.unwrap_or_default())
        .build()
}

/// Serializes a set of [`Finding`]s into a SARIF 2.1.0 log, one `run` per
/// distinct `tool_name` (findings from the same scanner share a run, per the
/// SARIF spec's "a run can only contain results produced by a single tool"
/// constraint).
///
/// Grouping keys a [`BTreeMap`] so the emitted run order is deterministic
/// rather than depending on `findings`' incoming order.
pub fn to_sarif(findings: &[Finding]) -> Sarif {
    let mut by_tool: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
    for finding in findings {
        by_tool
            .entry(finding.tool_name.as_str())
            .or_default()
            .push(finding);
    }

    let runs: Vec<Run> = by_tool
        .into_iter()
        .map(|(tool_name, tool_findings)| {
            let driver = ToolComponent::builder().name(tool_name).build();
            let results: Vec<SarifResult> =
                tool_findings.into_iter().map(finding_to_result).collect();
            Run::builder()
                .tool(Tool::from(driver))
                .results(results)
                .build()
        })
        .collect();

    Sarif::builder()
        .version(serde_json::json!(SARIF_VERSION))
        .runs(runs)
        .build()
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;

    use super::*;

    fn sample_finding() -> Finding {
        Finding {
            tool_name: "osv-scanner".to_string(),
            rule_id: "CVE-2024-0001".to_string(),
            level: Severity::Error,
            reasons: vec!["vulnerable version of tokio in use".to_string()],
            source_location: Some(SourceLocation {
                file_path: Utf8PathBuf::from("Cargo.lock"),
                start_line: Some(12),
                start_column: None,
            }),
        }
    }

    #[test]
    fn to_sarif_round_trips_through_from_sarif() {
        let findings = vec![sample_finding()];
        let sarif = to_sarif(&findings);

        // Round trip through real JSON serialization, not just the in-memory
        // struct, so this also proves the wire format is well-formed SARIF.
        let json = serde_json::to_string(&sarif).expect("sarif serializes");
        let parsed: Sarif = serde_json::from_str(&json).expect("sarif deserializes");

        let round_tripped = from_sarif(&parsed).expect("round-tripped findings are valid");
        assert_eq!(round_tripped, findings);
    }

    #[test]
    fn to_sarif_sets_the_2_1_0_version() {
        let sarif = to_sarif(&[sample_finding()]);
        assert_eq!(sarif.version, serde_json::json!("2.1.0"));
    }

    /// A literal, OSV-Scanner-shaped SARIF log (rule = CVE id in
    /// `results[].ruleId`, a `Cargo.lock` artifact location, per the shape
    /// documented at https://google.github.io/osv-scanner/output/) — this is
    /// the "real OSV-Scanner sample fixture" the acceptance spec calls for.
    const OSV_SCANNER_SAMPLE: &str = r#"{
        "version": "2.1.0",
        "$schema": "https://schemastore.azurewebsites.net/schemas/json/sarif-2.1.0.json",
        "runs": [
            {
                "tool": {
                    "driver": {
                        "name": "osv-scanner",
                        "informationUri": "https://github.com/google/osv-scanner",
                        "rules": [
                            {
                                "id": "CVE-2022-24713",
                                "shortDescription": {
                                    "text": "regex: unbounded resource consumption"
                                }
                            }
                        ]
                    }
                },
                "results": [
                    {
                        "ruleId": "CVE-2022-24713",
                        "level": "error",
                        "message": {
                            "text": "Package 'regex' is vulnerable to CVE-2022-24713."
                        },
                        "locations": [
                            {
                                "physicalLocation": {
                                    "artifactLocation": {
                                        "uri": "Cargo.lock"
                                    }
                                }
                            }
                        ]
                    }
                ]
            }
        ]
    }"#;

    #[test]
    fn from_sarif_parses_a_real_osv_scanner_shaped_sample() {
        let sarif: Sarif = serde_json::from_str(OSV_SCANNER_SAMPLE).expect("sample is valid JSON");
        let findings = from_sarif(&sarif).expect("well-formed sample parses to valid findings");

        assert_eq!(findings.len(), 1);
        let finding = &findings[0];
        assert_eq!(finding.tool_name, "osv-scanner");
        assert_eq!(finding.rule_id, "CVE-2022-24713");
        assert_eq!(finding.level, Severity::Error);
        assert_eq!(
            finding.reasons,
            vec!["Package 'regex' is vulnerable to CVE-2022-24713.".to_string()]
        );
        assert_eq!(
            finding.source_location,
            Some(SourceLocation {
                file_path: Utf8PathBuf::from("Cargo.lock"),
                start_line: None,
                start_column: None,
            })
        );
    }

    #[test]
    fn from_sarif_rejects_a_result_with_no_rule_id() {
        let sarif: Sarif = serde_json::from_str(
            r#"{
                "version": "2.1.0",
                "runs": [{
                    "tool": {"driver": {"name": "zizmor"}},
                    "results": [{
                        "message": {"text": "some finding"},
                        "locations": [{
                            "physicalLocation": {
                                "artifactLocation": {"uri": ".github/workflows/ci.yml"}
                            }
                        }]
                    }]
                }]
            }"#,
        )
        .unwrap();

        assert_eq!(from_sarif(&sarif).unwrap_err(), SarifError::MissingRuleId);
    }

    #[test]
    fn from_sarif_rejects_a_result_with_no_locations() {
        let sarif: Sarif = serde_json::from_str(
            r#"{
                "version": "2.1.0",
                "runs": [{
                    "tool": {"driver": {"name": "zizmor"}},
                    "results": [{
                        "ruleId": "unpinned-image",
                        "message": {"text": "Dockerfile FROM is not pinned by digest"}
                    }]
                }]
            }"#,
        )
        .unwrap();

        assert_eq!(
            from_sarif(&sarif).unwrap_err(),
            SarifError::InvalidFinding(FindingError::MissingSourceLocation)
        );
    }

    #[test]
    fn from_sarif_rejects_a_result_with_a_blank_message() {
        let sarif: Sarif = serde_json::from_str(
            r#"{
                "version": "2.1.0",
                "runs": [{
                    "tool": {"driver": {"name": "zizmor"}},
                    "results": [{
                        "ruleId": "unpinned-image",
                        "message": {"text": "   "},
                        "locations": [{
                            "physicalLocation": {
                                "artifactLocation": {"uri": "Dockerfile"}
                            }
                        }]
                    }]
                }]
            }"#,
        )
        .unwrap();

        assert_eq!(
            from_sarif(&sarif).unwrap_err(),
            SarifError::InvalidFinding(FindingError::EmptyReasons)
        );
    }

    #[test]
    fn defaulted_sarif_level_maps_to_warning_per_spec() {
        assert_eq!(level_to_severity(None), Severity::Warning);
    }
}
