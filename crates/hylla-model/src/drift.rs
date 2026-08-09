//! `DriftFinding` — a dependency-drift observation surfaced by
//! `Storage::dep_drift` and the `hylla-deps` drift-checker (SPEC §6.12,
//! `docs/archive/RUST_REWRITE_EVALUATION.md` `checks-gdd` KEEP item: "the dep-drift
//! vuln JOIN... the only piece that ran live end-to-end").
//!
//! This is a pure read-side projection shape, not a `ChangeSet` write item —
//! it does not implement [`crate::node::Validate`] because it is never
//! written through the atomic `apply()` path; it is produced on demand by
//! comparing a manifest/lockfile against upstream/vulnerability data and
//! returned directly to the caller.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

/// The category of drift a [`DriftFinding`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DriftKind {
    /// The locked/installed version is behind the latest known release.
    OutOfDate,
    /// The locked/installed version has a known vulnerability.
    Vulnerable,
    /// The locked/installed version has been yanked from its registry.
    Yanked,
}

/// A single dependency-drift observation for one package in one ecosystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftFinding {
    /// Package name as it appears in the manifest/lockfile.
    pub package: SmolStr,
    /// Ecosystem the package belongs to (e.g. `cargo`, `npm`, `go`).
    pub ecosystem: SmolStr,
    /// The version currently locked/installed.
    pub current_version: SmolStr,
    /// The version the drift is measured against (latest release, or the
    /// first patched version for a `Vulnerable` finding).
    pub expected_version: SmolStr,
    /// What kind of drift this is.
    pub kind: DriftKind,
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn finding() -> DriftFinding {
        DriftFinding {
            package: SmolStr::from("tokio"),
            ecosystem: SmolStr::from("cargo"),
            current_version: SmolStr::from("1.0.0"),
            expected_version: SmolStr::from("1.40.0"),
            kind: DriftKind::OutOfDate,
        }
    }

    #[test]
    fn drift_finding_round_trips_through_serde() {
        let f = finding();
        let json = serde_json::to_string(&f).unwrap();
        let back: DriftFinding = serde_json::from_str(&json).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn drift_kind_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&DriftKind::OutOfDate).unwrap(),
            "\"out_of_date\""
        );
        assert_eq!(
            serde_json::to_string(&DriftKind::Vulnerable).unwrap(),
            "\"vulnerable\""
        );
        assert_eq!(
            serde_json::to_string(&DriftKind::Yanked).unwrap(),
            "\"yanked\""
        );
    }
}
