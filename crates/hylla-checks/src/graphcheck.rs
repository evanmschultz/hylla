//! The `GraphCheck` port — a flat, pluggable check over graph queries.
//!
//! Modeled on Go's `go/analysis` `Analyzer` shape (SPEC §6.12: `Name`, `Doc`,
//! `Run(graph) []Finding`), collapsed to the minimum this rebuild needs: a
//! check reads the graph through [`hylla_storage::Storage`] (never a test
//! runner or linter it shells out to — §1.1.14) and returns the
//! [`Finding`]s it judges. Landing those findings onto the graph as nodes is
//! a SEPARATE concern ([`crate::sarif_ingest::land_findings`]), so a check
//! implementation stays a pure read+judge step that is trivial to unit-test
//! against an in-process store.

use async_trait::async_trait;
use hylla_findings::Finding;
use hylla_model::ArtifactRef;
use hylla_storage::{Storage, StorageError};
use thiserror::Error;

/// Errors a [`GraphCheck::run`] can fail with.
///
/// Kept as a typed, single-variant-for-now enum (never string-matched)
/// rather than reusing `StorageError` directly, so a future check that adds
/// its own failure mode (e.g. a malformed graph shape it cannot judge) has
/// somewhere to put it without every existing caller's `match` needing to
/// change shape.
#[derive(Debug, Error)]
pub enum CheckError {
    /// The underlying graph read failed.
    #[error("graph check storage read failed: {0}")]
    Storage(#[from] StorageError),
}

/// A native, graph-query-driven check.
///
/// `Send + Sync` so a check registry can hold `Vec<Box<dyn GraphCheck>>` and
/// run several concurrently (SPEC §1.1.17 concurrent-by-construction);
/// `#[async_trait]` keeps the trait object-safe with an `async fn` the same
/// way `hylla_storage::Storage` does.
#[async_trait]
pub trait GraphCheck: Send + Sync {
    /// A short, stable identifier for this check (e.g.
    /// `"topology.god-object"`) — the `go/analysis` `Analyzer.Name`
    /// counterpart.
    fn name(&self) -> &str;

    /// A one-line human-readable description of what this check flags.
    fn doc(&self) -> &str;

    /// Reads `artifact` through `store` at whatever point `store` answers at —
    /// a pinned view answers at its caller's pin — and returns
    /// every [`Finding`] this check judges. Never mutates storage, never
    /// invokes an external process (§1.1.14) — a check that needs external
    /// tool output ingests it as SARIF via [`crate::sarif_ingest`] instead of
    /// running the tool itself.
    async fn run(
        &self,
        store: &dyn Storage,
        artifact: &ArtifactRef,
    ) -> Result<Vec<Finding>, CheckError>;
}
