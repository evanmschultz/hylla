//! Dependency surfaces: manifest/lock parsing, drift checking, and the
//! cross-surface vulnerability JOIN.
//!
//! The dep-drift vuln JOIN is the ONE piece of the Go MVP's heuristic-check
//! design that "ran live end-to-end" — two dependency surfaces (a manifest's
//! declared requirements, a lockfile's resolved versions) compared at
//! query time rather than baked into ingest-time edges. This crate ports
//! that design: [`manifest`] parses the two surfaces per ecosystem (and
//! [`pnpm`] reads pnpm's YAML lock),
//! [`drift`] computes the three drift kinds a mismatch between them can
//! represent, and [`join`] lands those drift findings onto the graph
//! (reusing [`hylla_findings::Finding`]'s falsifiability contract) and reads
//! them back JOINed against whatever else `flags` a graph node — CI
//! workflow findings, Dockerfile findings, or any other SARIF-ingested
//! surface — so a caller can query "everything wrong with this repo" across
//! surfaces in one graph read instead of running N separate tools.

pub mod drift;
pub mod join;
pub mod manifest;
pub mod nav;
pub mod pnpm;

pub use drift::{DepDrift, DriftChecker, DriftKind};
pub use join::{
    CrossSurfaceFinding, DriftLandReport, JoinError, cross_surface_findings, land_drift_findings,
};
pub use manifest::{
    CargoManifestParser, DeclaredDep, GoManifestParser, LockEdge, LockedDep, ManifestError,
    ManifestParser, NpmManifestParser, PoetryManifestParser, YarnManifestParser,
};
pub use nav::{DepGraphReport, DependencyGraph, build_dependency_graph, dep_package_id};
pub use pnpm::{PnpmImporterDep, PnpmManifestParser};
