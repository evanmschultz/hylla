//! Graph-query checks and SARIF ingest for Hylla (SPEC §6.12).
//!
//! Two ways a [`hylla_findings::Finding`] reaches Hylla's graph:
//!
//! - **SARIF ingest** ([`sarif_ingest`]) — the PRIMARY path. Hylla never
//!   reimplements a scanner (OSV-Scanner, zizmor, hadolint, Trivy, ...); it
//!   ingests their SARIF output (already parsed into [`hylla_findings::Finding`]
//!   by `hylla-findings`) and lands it onto the graph as finding nodes edged
//!   to the code/doc nodes they reference by `(path, range)`.
//! - **Native checks** ([`graphcheck`], [`topology`]) — a flat
//!   [`graphcheck::GraphCheck`] trait, modeled on Go's `go/analysis`
//!   `Analyzer` shape, over graph queries only. Hylla NEVER runs a test
//!   runner or an external linter as part of a check (SPEC §1.1.14) — a
//!   check that needs a scanner's output ingests it as SARIF instead of
//!   shelling out to the scanner itself.

pub mod graphcheck;
pub mod sarif_ingest;
pub mod tier2_pairing;
pub mod topology;
pub mod unit_scope;

pub use graphcheck::{CheckError, GraphCheck};
pub use sarif_ingest::{IngestError, LandReport, land_findings, land_published_findings};
pub use tier2_pairing::{LockBalanceCheck, ResourceLeakCheck, SpawnHygieneCheck};
pub use topology::GodObjectCheck;
pub use unit_scope::{DeclaredUnits, LanguageOf, UnitScopeError};
