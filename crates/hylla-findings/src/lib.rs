//! Falsifiable findings and SARIF 2.1.0 interchange for Hylla.
//!
//! `hylla-findings` is the shared vocabulary two later Wave-5 crates depend
//! on: `hylla-checks`' SARIF ingest turns external scanner output (OSV-Scanner,
//! zizmor, hadolint, Trivy, ...) into [`Finding`]s via [`sarif::from_sarif`],
//! and `hylla-deps`' cross-surface vulnerability JOIN reads those same
//! `Finding`s back off the graph. Keeping the type and its SARIF interchange
//! in one small crate means every consumer agrees on what a finding *is*
//! (falsifiable: it must carry `reasons` and a `source_location`, see
//! [`finding::Finding::validate`]) instead of each surface inventing its own
//! shape for "a thing a scanner said".

pub mod finding;
pub mod sarif;

pub use finding::{Finding, FindingError, Severity, SourceLocation};
pub use sarif::{SarifError, from_sarif, to_sarif};
