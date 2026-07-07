//! The falsifiable [`Finding`] type.
//!
//! A `Finding` is Hylla's internal representation of a single result raised
//! by an external scanner (OSV-Scanner, zizmor, hadolint, Trivy, ...) once it
//! has been ingested off SARIF (see [`crate::sarif`]). "Falsifiable" is a
//! product invariant, not a style preference: a finding that cannot point at
//! *why* it fired (`reasons`) or *where* (`source_location`) is not
//! trustworthy evidence for the cross-surface vulnerability JOIN this crate
//! exists to feed — so [`Finding::validate`] rejects it rather than letting a
//! vague or unlocated finding silently land on the graph.

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors raised by [`Finding::validate`].
///
/// Kept as a typed enum (never string-matched) per the workspace error
/// policy: callers branch on the variant to decide how to react to an
/// untrustworthy finding.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum FindingError {
    /// A finding with zero reasons carries no evidence for *why* it fired —
    /// it cannot be falsified, audited, or explained to a human, so it is
    /// rejected rather than landed on the graph.
    #[error("finding must carry at least one reason")]
    EmptyReasons,
    /// A finding with no source location cannot be anchored to a graph node
    /// (the cross-surface JOIN needs a concrete place to attach the
    /// finding), so it is rejected rather than landed unanchored.
    #[error("finding must carry a source location")]
    MissingSourceLocation,
}

/// SARIF's four-value severity scale (SARIF 2.1.0 §3.27.10 `result.level`),
/// mirrored here rather than re-exporting `serde_sarif::sarif::ResultLevel`
/// directly so `hylla-findings` consumers never need to depend on the SARIF
/// crate's exact enum shape to read a `Finding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    /// The finding is informational and carries no inherent risk.
    None,
    /// The finding is worth noting but is not itself actionable.
    Note,
    /// The finding indicates a problem that should be reviewed.
    Warning,
    /// The finding indicates a definite problem.
    Error,
}

/// Where a [`Finding`] points on the filesystem.
///
/// Line/column are optional because some scanners (dependency-manifest
/// checkers in particular) only resolve a finding to a whole file, not a
/// byte range within it — `hylla-gdd`'s [`hylla_model::Locator`] region
/// anchor is a stricter, byte-addressable superset used once a finding is
/// JOINed onto an actual graph node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    /// Repo-relative (or scanner-reported) path of the file the finding
    /// points into.
    pub file_path: Utf8PathBuf,
    /// 1-based start line, when the scanner resolved one.
    pub start_line: Option<u32>,
    /// 1-based start column, when the scanner resolved one.
    pub start_column: Option<u32>,
}

/// A single falsifiable finding ingested from an external scanner's SARIF
/// output.
///
/// `reasons` and `source_location` are `Option`/possibly-empty rather than
/// type-level-required so a SARIF result that arrives without them can still
/// be represented long enough for [`Finding::validate`] to reject it with a
/// specific reason, instead of the ingest path having to invent a location
/// or reason out of thin air (which would be a silent fabrication, not a
/// falsifiable finding).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// The scanner that produced this finding (SARIF `run.tool.driver.name`,
    /// e.g. `"osv-scanner"`, `"zizmor"`).
    pub tool_name: String,
    /// The scanner's stable rule/vulnerability identifier (SARIF
    /// `result.ruleId`, e.g. a CVE/GHSA id or a lint rule name).
    pub rule_id: String,
    /// The severity the scanner assigned.
    pub level: Severity,
    /// Why the finding fired — at least one entry is required by
    /// [`Finding::validate`]. Populated from the scanner's result message,
    /// split into non-empty lines so a multi-line explanation becomes
    /// multiple falsifiable reasons rather than one opaque blob.
    pub reasons: Vec<String>,
    /// Where the finding points — required by [`Finding::validate`].
    pub source_location: Option<SourceLocation>,
}

impl Finding {
    /// Checks the falsifiability invariant: at least one reason, and a
    /// source location.
    ///
    /// This is a separate step from construction (rather than a
    /// `try_new`/private-field pattern) to match the rest of the workspace's
    /// domain-type convention (see `hylla_model::Locator::validate`): the
    /// struct stays a plain, freely-constructible data carrier — including
    /// across the SARIF ingest boundary, where an untrusted external result
    /// must be representable even when it turns out to be invalid — and
    /// callers decide when to enforce the invariant.
    pub fn validate(&self) -> Result<(), FindingError> {
        if self.reasons.is_empty() {
            return Err(FindingError::EmptyReasons);
        }
        if self.source_location.is_none() {
            return Err(FindingError::MissingSourceLocation);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn valid_finding() -> Finding {
        Finding {
            tool_name: "osv-scanner".to_string(),
            rule_id: "CVE-2024-0001".to_string(),
            level: Severity::Error,
            reasons: vec!["vulnerable dependency detected".to_string()],
            source_location: Some(SourceLocation {
                file_path: Utf8PathBuf::from("Cargo.lock"),
                start_line: Some(42),
                start_column: None,
            }),
        }
    }

    #[test]
    fn validate_accepts_a_well_formed_finding() {
        assert!(valid_finding().validate().is_ok());
    }

    #[test]
    fn validate_rejects_empty_reasons() {
        let mut finding = valid_finding();
        finding.reasons.clear();
        assert_eq!(finding.validate().unwrap_err(), FindingError::EmptyReasons);
    }

    #[test]
    fn validate_rejects_missing_source_location() {
        let mut finding = valid_finding();
        finding.source_location = None;
        assert_eq!(
            finding.validate().unwrap_err(),
            FindingError::MissingSourceLocation
        );
    }

    #[test]
    fn validate_reports_empty_reasons_before_missing_location() {
        // Both invariants are broken at once; EmptyReasons is checked first
        // so the error a caller sees is deterministic, not arbitrary.
        let mut finding = valid_finding();
        finding.reasons.clear();
        finding.source_location = None;
        assert_eq!(finding.validate().unwrap_err(), FindingError::EmptyReasons);
    }
}
