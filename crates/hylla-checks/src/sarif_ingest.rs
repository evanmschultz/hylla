//! SARIF ingest — the primary path external scanner findings take onto the
//! graph (SPEC §6.12: "Hylla never reimplements a scanner; it ingests
//! existing tools' SARIF findings onto graph nodes").
//!
//! Parsing SARIF itself is `hylla-findings`' job ([`hylla_findings::from_sarif`]);
//! this module's job starts one step later, with already-typed
//! [`Finding`]s: [`land_findings`] writes one `checks.Finding` node per
//! finding plus a `flags` edge to the real code/doc node it resolves to by
//! `(path, range)`, via the single atomic [`Storage::apply`] write
//! primitive — so a batch of findings lands in full or not at all, the same
//! all-or-nothing guarantee every other graph write gets.

use futures::StreamExt;
use hylla_findings::{Finding, FindingError, SourceLocation};
use hylla_model::{
    ArtifactRef, AxisWindows, ChangeSet, ConfidenceTier, Edge, EdgeFamily, IngestPosition, Node,
    NodeCore, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotWindow, TemporalError,
};
use hylla_storage::{Storage, StorageError};
use thiserror::Error;

/// The `algo_provenance` tag stamped on every `flags` edge this module
/// writes — `<algo-name>@<semver>` per SPEC §4.1, using this crate's own
/// version so a later change to the resolution heuristic is distinguishable
/// in provenance from an older ingest's edges.
const SARIF_INGEST_PROVENANCE: &str = concat!("sarif-ingest@", env!("CARGO_PKG_VERSION"));

/// The `kind` every finding node this module writes carries.
const FINDING_NODE_KIND: &str = "checks.Finding";

/// The `kind` every SARIF-sourced finding→code edge carries.
pub const FLAGS_EDGE_KIND: &str = "flags";

/// Errors [`land_findings`] can fail with.
#[derive(Debug, Error)]
pub enum IngestError {
    /// A finding in the batch failed the falsifiability invariant
    /// (`reasons`/`source_location`) before any write was attempted — the
    /// whole batch is rejected rather than landing some findings and
    /// silently dropping the malformed one.
    #[error("finding failed falsifiability validation before landing: {0}")]
    InvalidFinding(#[from] FindingError),
    /// The underlying graph read/write failed.
    #[error("graph storage error while landing findings: {0}")]
    Storage(#[from] StorageError),
    #[error("invalid finding publication position: {0}")]
    Temporal(#[from] TemporalError),
    #[error("SARIF landing requires a published ingest position for {0:?}")]
    MissingPublicationPosition(ArtifactRef),
}

/// What [`land_findings`] actually did — every count is real, never a
/// placeholder (SPEC §1.1.22 NO SILENT CAPS: a caller must be able to tell
/// "some findings could not be anchored to a node" from the report, not
/// discover it by noticing missing edges later).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LandReport {
    /// Number of finding nodes written.
    pub findings_landed: u64,
    /// Number of findings that resolved to a real code/doc node and got a
    /// `flags` edge.
    pub findings_edged: u64,
    /// Number of findings landed as a node but with NO resolvable target —
    /// the scanner pointed at a `(path, range)` this artifact's current
    /// graph has no node for (e.g. a generated file that was not ingested).
    pub findings_unmatched: u64,
}

/// Lands findings against the artifact's published ingest, without allocating an ingest.
/// The edit clock remains independent of all three published axes.
///
/// # Errors
/// Refuses a scope with no published ingest, or propagates storage and finding errors.
pub async fn land_published_findings(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    version: Snapshot,
    findings: &[Finding],
) -> Result<LandReport, IngestError> {
    if findings.is_empty() {
        return Ok(LandReport::default());
    }
    let position = match store.ingest_producer_state(artifact).await? {
        hylla_storage::IngestProducerState::Published(provenance) => provenance.position,
        hylla_storage::IngestProducerState::FreshScope => {
            return Err(IngestError::MissingPublicationPosition(artifact.clone()));
        }
    };
    land_findings(store, artifact, version, position, findings).await
}

/// Lands `findings` onto `artifact`'s graph at the independent edit `version`
/// and caller-resolved ingest `position`: one finding node
/// per finding, edged to the code/doc node it resolves to by `(path,
/// range)` when one exists.
///
/// Resolution reads every node currently in `artifact`'s scope that carries
/// a [`hylla_model::Locator`] (client-side filtered — `NodeQuery` has no
/// path predicate, and adding one is out of this unit's scope) and matches
/// on file basename plus line containment; see [`resolve_node`]. This is a
/// heuristic, not a structural fact, so every `flags` edge is tagged
/// [`ConfidenceTier::Inferred`], never `Extracted`.
///
/// # Errors
/// - [`IngestError::InvalidFinding`] if any finding in the batch is not
///   falsifiable — checked for every finding BEFORE any write, so a failure
///   here guarantees zero writes happened.
/// - [`IngestError::Storage`] if the underlying read or the atomic `apply`
///   fails.
pub async fn land_findings(
    store: &dyn Storage,
    artifact: &ArtifactRef,
    version: Snapshot,
    position: IngestPosition,
    findings: &[Finding],
) -> Result<LandReport, IngestError> {
    if findings.is_empty() {
        return Ok(LandReport::default());
    }
    let axes = AxisWindows::open(position)?;
    for finding in findings {
        finding.validate()?;
    }

    let scope = Scope::Artifact(artifact.clone());
    let mut candidates: Vec<Node> = Vec::new();
    let mut stream = store.nodes(NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    while let Some(node) = stream.next().await {
        candidates.push(node?);
    }
    drop(stream);

    let mut cs_nodes = Vec::with_capacity(findings.len());
    let mut cs_edges = Vec::new();
    let mut edged = 0u64;
    let mut unmatched = 0u64;

    for finding in findings {
        // `validate()` above already guarantees `Some`; `expect` here
        // documents that invariant rather than re-deriving a default.
        let location = finding
            .source_location
            .as_ref()
            .expect("finding.validate() guarantees a source_location");

        // The id is derived from the finding's own content — tool, rule and
        // exact source location — never from its position in `findings`.
        // SARIF result ordering is not guaranteed stable across scanner
        // runs (and a single run commonly repeats one `rule_id` at several
        // locations, e.g. zizmor's unpinned-uses firing once per unpinned
        // step), so a batch-index-derived id would let a re-ingest with
        // different ordering silently reassign an existing finding node's
        // identity to a different finding. Keying on
        // `(tool, rule, file, line, column)` instead makes the same
        // real-world finding upsert to the same id across ingests, and
        // gives two distinct findings distinct ids as long as they don't
        // share an exact location — the same guarantee the rest of the
        // workspace's identity convention gives real code nodes (derived
        // from path/symbol, never a batch index).
        let finding_id = NodeIdBuilder::new(artifact)
            .segment("findings")
            .segment(finding.tool_name.as_str())
            .segment(finding.rule_id.as_str())
            .segment(location.file_path.as_str())
            .segment(
                location
                    .start_line
                    .map(|line| line.to_string())
                    .unwrap_or_else(|| "-".to_string()),
            )
            .segment(
                location
                    .start_column
                    .map(|col| col.to_string())
                    .unwrap_or_else(|| "-".to_string()),
            )
            .build();

        cs_nodes.push(Node {
            core: NodeCore {
                id: finding_id.clone(),
                scope: scope.clone(),
                kind: FINDING_NODE_KIND.into(),
                name: format!("{}: {}", finding.tool_name, finding.rule_id).into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes,
            version: SnapshotWindow::open(version),
            enrichment: None,
        });

        if let Some(target) = resolve_node(&candidates, location) {
            cs_edges.push(Edge {
                from: finding_id,
                to: target.core.id.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(FLAGS_EDGE_KIND.into()),
                scope: scope.clone(),
                algo_provenance: SARIF_INGEST_PROVENANCE.into(),
                confidence: 0.7,
                confidence_tier: ConfidenceTier::Inferred,
                veracity: None,
                span: None,
                axes,
                version: SnapshotWindow::open(version),
            });
            edged += 1;
        } else {
            unmatched += 1;
        }
    }

    let report = store
        .apply(ChangeSet {
            scope,
            position,
            evict_file_paths: Vec::new(),
            nodes: cs_nodes,
            edges: cs_edges,
        })
        .await?;

    Ok(LandReport {
        findings_landed: report.nodes_written,
        findings_edged: edged,
        findings_unmatched: unmatched,
    })
}

/// Resolves a SARIF-sourced [`SourceLocation`] to the most specific
/// candidate [`Node`] it points into, or `None` if no candidate matches.
///
/// Matching is by file basename (scanners report paths in wildly different
/// conventions — repo-relative for `zizmor`, an absolute `file://` URI for
/// `osv-scanner` — so a basename match is the only heuristic that survives
/// both) plus, when the finding carries a line, containment within the
/// candidate's line range. Among containing candidates, the one with the
/// SMALLEST line span wins — the most specific enclosing node, e.g. a
/// function over its containing file.
fn resolve_node<'a>(candidates: &'a [Node], location: &SourceLocation) -> Option<&'a Node> {
    let finding_name = location.file_path.file_name()?;

    candidates
        .iter()
        .filter_map(|node| {
            let locator = node.core.locator.as_ref()?;
            if locator.file_path.file_name() != Some(finding_name) {
                return None;
            }
            let span = match location.start_line {
                Some(line) if (locator.start_line..=locator.end_line).contains(&line) => {
                    locator.end_line - locator.start_line
                }
                Some(_) => return None,
                None => locator.end_line - locator.start_line,
            };
            Some((node, span))
        })
        .min_by_key(|(_, span)| *span)
        .map(|(node, _)| node)
}

#[cfg(test)]
mod tests {
    use hylla_model::{HashHex, Locator, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn locator(path: &str, start_line: u32, end_line: u32) -> Locator {
        Locator {
            file_path: path.into(),
            start_byte: 0,
            end_byte: 10,
            start_line,
            start_col: 0,
            end_line,
            end_col: 1,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    fn fixture_position() -> IngestPosition {
        IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                value: 3 << 42,
                draft: false,
            },
            git: Some(83),
            snapshot: hylla_model::IngestCount::try_from(19).unwrap(),
        }
    }

    fn node(name: &str, locator: Locator) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(name).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: name.into(),
                locator: Some(locator),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: AxisWindows::open(fixture_position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn loc(path: &str, line: Option<u32>) -> SourceLocation {
        SourceLocation {
            file_path: path.into(),
            start_line: line,
            start_column: None,
        }
    }

    #[test]
    fn resolve_picks_the_containing_node_by_basename_and_line() {
        let file_node = node("ci.yml", locator("ci.yml", 1, 200));
        let step_node = node("step", locator("ci.yml", 49, 50));
        let candidates = vec![file_node, step_node.clone()];

        let resolved = resolve_node(&candidates, &loc("ci.yml", Some(49))).unwrap();
        assert_eq!(
            resolved.core.id, step_node.core.id,
            "most specific span wins"
        );
    }

    #[test]
    fn resolve_matches_by_basename_across_full_file_uris() {
        // osv-scanner reports an absolute `file://.../Cargo.lock` URI;
        // Hylla's own node locator is repo-relative — only the basename
        // aligns.
        let candidates = vec![node("lockfile", locator("Cargo.lock", 1, 500))];
        let resolved = resolve_node(
            &candidates,
            &loc("file:///home/dev/src/project/Cargo.lock", None),
        )
        .unwrap();
        assert_eq!(resolved.core.name.as_str(), "lockfile");
    }

    #[test]
    fn resolve_returns_none_when_no_candidate_matches() {
        let candidates = vec![node("other", locator("other.rs", 1, 10))];
        assert!(resolve_node(&candidates, &loc("ci.yml", Some(5))).is_none());
    }

    #[test]
    fn resolve_returns_none_when_line_is_outside_every_candidates_range() {
        let candidates = vec![node("f", locator("ci.yml", 1, 10))];
        assert!(resolve_node(&candidates, &loc("ci.yml", Some(500))).is_none());
    }

    #[test]
    fn resolve_ignores_candidates_with_no_locator() {
        let mut no_locator = node("doc", locator("ci.yml", 1, 10));
        no_locator.core.locator = None;
        let candidates = vec![no_locator];
        assert!(resolve_node(&candidates, &loc("ci.yml", None)).is_none());
    }
}
