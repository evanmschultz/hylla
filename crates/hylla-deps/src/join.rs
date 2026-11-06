//! The cross-surface vulnerability JOIN (SPEC §6.12): landing dependency
//! drift findings onto the graph, and reading every `flags`-edged finding
//! back regardless of which surface (dep manifest, CI workflow, Dockerfile,
//! ...) it points into.
//!
//! [`land_drift_findings`] mirrors `hylla-checks`' SARIF-ingest landing
//! shape (one finding node per finding, a `flags` edge to whatever it
//! resolves to) so dep-drift findings and SARIF-ingested findings share one
//! vocabulary on the graph without this crate depending on `hylla-checks`.
//! [`cross_surface_findings`] is the JOIN itself: it does not care which
//! producer wrote a `flags` edge — it classifies every finding by the
//! STRUCTURAL KIND PREFIX of the node it targets (`deps.*`, `build.*`,
//! `docker.*`, ...), which is exactly what "queryable together on one
//! graph" means for this unit's acceptance.

use std::collections::HashMap;

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_findings::{Finding, FindingError, Severity, SourceLocation};
use hylla_model::{
    ArtifactRef, AxisWindows, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery,
    IngestPosition, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot,
    SnapshotWindow, TemporalError,
};
use hylla_storage::{Storage, StorageError};
use thiserror::Error;

use crate::drift::{DepDrift, DriftKind};

/// The `kind` every dep-drift finding node this module writes carries.
const DRIFT_FINDING_NODE_KIND: &str = "deps.Finding";

/// The edge kind a finding node uses to point at the graph node it flags —
/// the same convention `hylla-checks`' SARIF ingest uses, so this crate's
/// findings and SARIF-ingested findings are queryable by the identical
/// [`cross_surface_findings`] JOIN without either crate depending on the
/// other.
pub const FLAGS_EDGE_KIND: &str = "flags";

/// The `algo_provenance` tag stamped on every `flags` edge this module
/// writes — `<algo-name>@<semver>` per SPEC §4.1, so a later change to the
/// drift-checking logic is distinguishable in provenance from an older run.
const DRIFT_PROVENANCE: &str = concat!("hylla-deps@", env!("CARGO_PKG_VERSION"));

/// Errors [`land_drift_findings`]/[`cross_surface_findings`] can fail with.
#[derive(Debug, Error)]
pub enum JoinError {
    #[error("invalid dep-drift ingest position: {0}")]
    Temporal(#[from] TemporalError),
    /// A drift finding failed the falsifiability invariant before any write
    /// was attempted — the whole batch is rejected rather than landing some
    /// findings and silently dropping the malformed one.
    #[error("drift finding failed falsifiability validation before landing: {0}")]
    InvalidFinding(#[from] FindingError),
    /// The underlying graph read/write failed.
    #[error("graph storage error in the dep-drift JOIN: {0}")]
    Storage(#[from] StorageError),
}

/// What [`land_drift_findings`] actually did — every count real, never a
/// placeholder (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DriftLandReport {
    /// Number of drift finding nodes written.
    pub findings_landed: u64,
    /// Number of findings that resolved to a target node (via
    /// `target_for_package`) and got a `flags` edge.
    pub findings_edged: u64,
}

/// Maps a [`DriftKind`] to the stable rule-id string a finding node/finding
/// record carries — mirrors how a SARIF result's `ruleId` names a specific
/// check, so a dep-drift finding is filterable/groupable the same way a
/// SARIF-ingested one is.
fn drift_kind_rule_id(kind: DriftKind) -> &'static str {
    match kind {
        DriftKind::ManifestOnly => "manifest-only",
        DriftKind::LockOnly => "lock-only",
        DriftKind::VersionMismatch => "version-mismatch",
    }
}

/// Renders one human-readable reason for a [`DepDrift`] — the falsifiable
/// "why" [`Finding::validate`] requires.
fn drift_reason(drift: &DepDrift) -> String {
    match drift.kind {
        DriftKind::ManifestOnly => format!(
            "{} is declared in the manifest (requirement {}) but has no locked version",
            drift.package,
            drift.manifest_version.as_deref().unwrap_or("?"),
        ),
        DriftKind::LockOnly => format!(
            "{} has a locked version ({}) but is not declared in the manifest",
            drift.package,
            drift.locked_version.as_deref().unwrap_or("?"),
        ),
        DriftKind::VersionMismatch => format!(
            "{} manifest requirement {} does not match locked version {}",
            drift.package,
            drift.manifest_version.as_deref().unwrap_or("?"),
            drift.locked_version.as_deref().unwrap_or("?"),
        ),
    }
}

/// Lands `drifts` onto `artifact`'s graph at `version`: one `deps.Finding`
/// node per drift, edged to the target node `target_for_package` resolves
/// for that package (when the caller can supply one — resolution to a real
/// manifest/lock node is the caller's job, mirroring
/// `hylla-checks::sarif_ingest::land_findings`'s split between "land the
/// finding" and "resolve what it points at").
///
/// # Errors
/// - [`JoinError::InvalidFinding`] if any drift's derived finding fails
///   falsifiability — checked for every drift BEFORE any write, so a
///   failure here guarantees zero writes happened.
/// - [`JoinError::Storage`] if the underlying atomic `apply` fails.
pub async fn land_drift_findings(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    version: Snapshot,
    position: IngestPosition,
    manifest_file: &Utf8PathBuf,
    drifts: &[DepDrift],
    target_for_package: &HashMap<String, NodeId>,
) -> Result<DriftLandReport, JoinError> {
    let axes = AxisWindows::open(position)?;
    if drifts.is_empty() {
        return Ok(DriftLandReport::default());
    }

    let scope = Scope::Artifact(artifact.clone());
    let mut nodes = Vec::with_capacity(drifts.len());
    let mut edges = Vec::new();
    let mut edged = 0u64;

    for drift in drifts {
        let finding = Finding {
            tool_name: "hylla-deps".to_string(),
            rule_id: drift_kind_rule_id(drift.kind).to_string(),
            level: Severity::Warning,
            reasons: vec![drift_reason(drift)],
            source_location: Some(SourceLocation {
                file_path: manifest_file.clone(),
                start_line: None,
                start_column: None,
            }),
        };
        finding.validate()?;

        // Keyed on ecosystem + drift kind + package (never a batch index)
        // so a re-run upserts the same finding node instead of minting a
        // new id each time — the same identity convention
        // `hylla-checks::sarif_ingest` uses for its own finding nodes.
        let finding_id = NodeIdBuilder::new(artifact)
            .segment("deps-findings")
            .segment(drift.ecosystem.as_str())
            .segment(drift_kind_rule_id(drift.kind))
            .segment(drift.package.as_str())
            .build();

        nodes.push(Node {
            core: NodeCore {
                id: finding_id.clone(),
                scope: scope.clone(),
                kind: DRIFT_FINDING_NODE_KIND.into(),
                name: format!("{}: {}", drift.package, drift_kind_rule_id(drift.kind)).into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(version),
            axes,
            enrichment: None,
        });

        if let Some(target) = target_for_package.get(&drift.package) {
            edges.push(Edge {
                from: finding_id,
                to: target.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(FLAGS_EDGE_KIND.into()),
                scope: scope.clone(),
                algo_provenance: DRIFT_PROVENANCE.into(),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(version),
                axes,
            });
            edged += 1;
        }
    }

    let report = store
        .apply(ChangeSet {
            scope,
            position,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await?;

    Ok(DriftLandReport {
        findings_landed: report.nodes_written,
        findings_edged: edged,
    })
}

/// One `flags` edge JOINed against the structural surface its target node
/// belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossSurfaceFinding {
    /// The finding node's id.
    pub finding_id: NodeId,
    /// The finding node's structural kind (e.g. `deps.Finding`,
    /// `checks.Finding`).
    pub finding_kind: String,
    /// The node the finding flags.
    pub target_id: NodeId,
    /// The target node's structural kind (e.g. `deps.Module`,
    /// `build.Workflow`, `docker.Stage`).
    pub target_kind: String,
    /// The surface the target belongs to — the kind's prefix before the
    /// first `.` (e.g. `"deps"`, `"build"`, `"docker"`), which is how a
    /// caller groups findings across the dep/CI/Dockerfile surfaces without
    /// hardcoding an exhaustive kind list.
    pub surface: String,
}

/// The surface a node kind belongs to: everything before the first `.`, or
/// the whole kind string if there is no `.` — a node kind with no namespace
/// separator is its own one-node surface rather than an error, since a
/// caller-supplied kind string is not this crate's invariant to enforce.
fn surface_of(kind: &str) -> String {
    kind.split('.').next().unwrap_or(kind).to_string()
}

/// Runs the cross-surface vulnerability JOIN over `artifact`'s CURRENT
/// (HEAD) graph: every `flags` edge, joined against its target node's kind
/// to classify which surface (`deps`, `build`/CI, `docker`, ...) the finding
/// belongs to.
///
/// This is a pure read over [`Storage::nodes`]/[`Storage::edges`] — both
/// cursor-drained by the adapter per SPEC §1.1.22, so this function sees
/// every matching row regardless of how large the graph is, never a
/// silently-capped subset.
///
/// # Errors
/// [`JoinError::Storage`] if either underlying stream errors.
pub async fn cross_surface_findings(
    store: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Vec<CrossSurfaceFinding>, JoinError> {
    let scope = Scope::Artifact(artifact.clone());

    let mut kind_by_id: HashMap<NodeId, String> = HashMap::new();
    let mut nodes = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    while let Some(node) = nodes.next().await {
        let node = node?;
        kind_by_id.insert(node.core.id, node.core.kind.to_string());
    }
    drop(nodes);

    let mut findings = Vec::new();
    let mut edges = store.edges(EdgeQuery {
        scope: Some(scope.clone()),
        kinds: vec![FLAGS_EDGE_KIND.into()],
        ..Default::default()
    });
    while let Some(edge) = edges.next().await {
        let edge = edge?;
        let Some(target_kind) = kind_by_id.get(&edge.to).cloned() else {
            // The edge points at a node not present in this scope's current
            // read (e.g. evicted since the edge was written) — skipped
            // rather than fabricating a surface for a target that no longer
            // resolves.
            continue;
        };
        let finding_kind = kind_by_id.get(&edge.from).cloned().unwrap_or_default();
        findings.push(CrossSurfaceFinding {
            surface: surface_of(&target_kind),
            finding_id: edge.from,
            finding_kind,
            target_id: edge.to,
            target_kind,
        });
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn surface_of_takes_the_kind_prefix_before_the_first_dot() {
        assert_eq!(surface_of("deps.Finding"), "deps");
        assert_eq!(surface_of("build.Workflow"), "build");
        assert_eq!(surface_of("docker.Stage"), "docker");
    }

    #[test]
    fn surface_of_a_kind_with_no_dot_is_the_whole_kind() {
        assert_eq!(surface_of("Unnamespaced"), "Unnamespaced");
    }

    #[test]
    fn drift_kind_rule_ids_are_stable_and_distinct() {
        assert_eq!(drift_kind_rule_id(DriftKind::ManifestOnly), "manifest-only");
        assert_eq!(drift_kind_rule_id(DriftKind::LockOnly), "lock-only");
        assert_eq!(
            drift_kind_rule_id(DriftKind::VersionMismatch),
            "version-mismatch"
        );
    }
}
