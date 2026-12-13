//! Dependency surfaces: manifest/lock parsing, drift checking, and the
//! cross-surface vulnerability JOIN.
//!
//! The dep-drift vuln JOIN is the ONE piece of the Go MVP's heuristic-check
//! design that "ran live end-to-end" — two dependency surfaces (a manifest's
//! declared requirements, a lockfile's resolved versions) compared at
//! query time rather than baked into ingest-time edges. This crate ports
//! that design: [`manifest`] parses the two surfaces per ecosystem (and
//! [`pnpm`] reads pnpm's YAML lock, `yarn_berry` yarn berry's, [`npm`]
//! npm's JSON lock, [`bun`] bun's JSONC lock, [`uv`] and [`pdm`] their TOML
//! locks, [`pipfile`] pipenv's JSON lock, and [`source`] names where each
//! pin came from),
//! [`drift`] computes the three drift kinds a mismatch between them can
//! represent, and [`join`] lands those drift findings onto the graph
//! (reusing [`hylla_findings::Finding`]'s falsifiability contract) and reads
//! them back JOINed against whatever else `flags` a graph node — CI
//! workflow findings, Dockerfile findings, or any other SARIF-ingested
//! surface — so a caller can query "everything wrong with this repo" across
//! surfaces in one graph read instead of running N separate tools.

pub mod bun;
pub mod drift;
pub mod join;
pub mod local_path;
pub mod manifest;
pub mod nav;
pub mod npm;
pub mod pdm;
pub mod pipfile;
pub mod pnpm;
pub mod source;
pub mod uv;
mod yaml;
mod yarn_berry;

pub use bun::BunManifestParser;
pub use drift::{DepDrift, DriftChecker, DriftKind};
pub use join::{
    CrossSurfaceFinding, DriftLandReport, JoinError, cross_surface_findings, land_drift_findings,
};
pub use manifest::{
    CargoManifestParser, DeclaredDep, GoManifestParser, LockEdge, LockGraph, LockedDep,
    ManifestError, ManifestParser, NpmManifestParser, PoetryManifestParser, UnresolvedDep,
    YarnManifestParser,
};
pub use nav::{
    DEP_PACKAGE_KIND, DEP_PACKAGE_SEGMENT, DepGraphReport, DependencyGraph, build_dependency_graph,
    dep_package_id,
};
pub use pdm::PdmManifestParser;
pub use pipfile::PipenvManifestParser;
pub use pnpm::{PnpmImporterDep, PnpmManifestParser};
pub use source::{LockSource, RegistryId};
pub use uv::UvManifestParser;
