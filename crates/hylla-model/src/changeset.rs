//! `ChangeSet` — the sole atomic write batch storage adapters accept.
//!
//! The Go MVP exposed five separate write methods with no cross-method
//! atomicity guarantee. This rebuild collapses every mutation into one
//! `apply(ChangeSet) -> ApplyReport` primitive: a batch either lands in full
//! or not at all. `evict_file_paths` carries incremental-re-ingest eviction
//! (nodes/edges sourced from a file that changed or was deleted) so a
//! re-ingest can express "replace everything under these paths" in the same
//! atomic batch as the new nodes/edges, rather than a separate delete pass
//! that could observe a torn intermediate state.

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ModelError;
use crate::edge::{Edge, EdgeError};
use crate::node::{Node, NodeError, validate_all};
use crate::scope::Scope;

/// Errors from [`ChangeSet::validate`] — the pre-write, all-or-nothing gate
/// a storage adapter's `apply()` runs before issuing any write.
#[derive(Debug, Error, PartialEq)]
pub enum ChangeSetError {
    /// A node in the batch failed its own validation.
    #[error("changeset node invalid: {0}")]
    Node(#[from] NodeError),
    /// An edge in the batch failed its own validation.
    #[error("changeset edge invalid: {0}")]
    Edge(#[from] EdgeError),
    /// The batch's own routing scope ref failed validation. Distinct from the
    /// per-item scope errors nested under [`Self::Node`]/[`Self::Edge`]: an
    /// empty nodes+edges batch reaches no item at all, so only this variant can
    /// carry the fault.
    #[error("changeset scope invalid: {0}")]
    InvalidScope(ModelError),
    #[error(transparent)]
    Temporal(#[from] crate::TemporalError),
    #[error("a committed edit window and its ingest axes disagree on whether the row is open")]
    CommittedLifecycleMismatch,
}

/// One atomic write batch: the ONLY unit `Storage::apply` accepts.
///
/// `scope` is the batch's routing key (an artifact snapshot, or corpus for
/// concept-only batches). Fields are `pub` and the type deserializes, so an
/// item may carry a DIFFERENT `ArtifactRef` than `scope`.
/// [`ChangeSet::validate`] checks the batch scope FIRST — its fault outranks
/// item faults — then each item's own scope independently; it never
/// cross-checks an item's scope against `scope`, so a mixed batch surfaces as
/// an item fault, not a batch one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeSet<P = crate::IngestPosition> {
    /// The scope this batch writes into.
    pub scope: Scope,
    /// Explicit operation context; corpus callers retain the ingest-position API.
    pub position: P,
    /// File paths whose previously-ingested nodes this same atomic write
    /// evicts (closes out) — e.g. a file deleted or fully re-parsed since the
    /// last ingest. Eviction closes the open NODE windows under each path and
    /// the open EDGE windows incident to the nodes it retires; in an evicting
    /// batch, an ingest-owned outbound edge that a re-stated node no longer
    /// declares closes too, while an edge another surface authored survives
    /// (the `eviction_*` cases in `hylla-test-support`'s storage contract).
    /// This does not make a dangling edge impossible: a batch may still add an
    /// edge to an endpoint that never existed, so reads keep filtering edges
    /// whose endpoint is absent at HEAD.
    pub evict_file_paths: Vec<Utf8PathBuf>,
    /// Nodes to upsert.
    pub nodes: Vec<Node>,
    /// Edges to upsert.
    pub edges: Vec<Edge>,
}

impl<P: Copy + Into<crate::OperationPosition>> ChangeSet<P> {
    pub fn into_operation(self) -> ChangeSet<crate::OperationPosition> {
        ChangeSet {
            scope: self.scope,
            position: self.position.into(),
            evict_file_paths: self.evict_file_paths,
            nodes: self.nodes,
            edges: self.edges,
        }
    }

    /// Validates the batch scope, then every node and edge, stopping at the
    /// first failure.
    ///
    /// A storage adapter's `apply()` must call this BEFORE performing any
    /// write: because validation never mutates storage, a failure here
    /// guarantees the batch produced zero writes, matching the
    /// all-or-nothing contract this type exists to express (see
    /// [`validate_all`]).
    ///
    /// Scope goes FIRST because it is the key the adapter routes the whole
    /// batch by: an unroutable batch is invalid whatever its contents, and
    /// item validation cannot substitute — a batch with no nodes and no edges
    /// has nothing else to check.
    ///
    /// # Errors
    /// Returns the first [`ChangeSetError`] encountered: scope, then nodes,
    /// then edges.
    pub fn validate(&self) -> Result<(), ChangeSetError> {
        self.validate_payload(false)
    }

    /// Enrichment retains an existing row's identity and clocks. The CAS adapter
    /// must also verify that the payload matches the persisted target in place.
    pub fn validate_enrichment_payload(&self) -> Result<(), ChangeSetError> {
        self.validate_payload(true)
    }

    fn validate_payload(&self, retain_starts: bool) -> Result<(), ChangeSetError> {
        if let Scope::Artifact(a) = &self.scope {
            a.validate().map_err(ChangeSetError::InvalidScope)?;
        }
        let position = self.position.into();
        position.validate()?;
        validate_all(self.nodes.iter())?;
        validate_all(self.edges.iter())?;
        if let crate::OperationPosition::WorkEdit(at) = position {
            if !matches!(self.scope, Scope::Artifact(_))
                || !self.evict_file_paths.is_empty()
                || self
                    .nodes
                    .iter()
                    .any(|node| !node.core.kind.starts_with("work."))
            {
                return Err(crate::TemporalError::BatchPositionMismatch.into());
            }
            for (edit, axes) in self
                .nodes
                .iter()
                .map(|node| (node.version, node.axes))
                .chain(self.edges.iter().map(|edge| (edge.version, edge.axes)))
            {
                if axes != crate::WorkEditPosition::windows(edit)?
                    || edit.version_end.unwrap_or(edit.version_start) != at.edit
                {
                    return Err(crate::TemporalError::BatchPositionMismatch.into());
                }
            }
            return Ok(());
        }
        if self
            .nodes
            .iter()
            .any(|node| node.core.kind.starts_with("work."))
        {
            return Err(crate::TemporalError::BatchPositionMismatch.into());
        }
        let (version_start, git_start, snapshot_start) = position.starts()?;
        let expected = crate::WindowEndpoints {
            version_start,
            git_start,
            snapshot_start,
            version_end: crate::OPEN_END,
            git_end: crate::OPEN_END,
            snapshot_end: crate::OPEN_END,
        };
        for (edit, window) in self
            .nodes
            .iter()
            .map(|node| (node.version, node.axes))
            .chain(self.edges.iter().map(|edge| (edge.version, edge.axes)))
        {
            // A working overlay may close only its edit clock. Committed retirement
            // must carry explicit finite ingest endpoints, never inferred coordinates.
            let working = |snapshot: crate::Snapshot| {
                snapshot.value() >= crate::Snapshot::SCALE && snapshot.is_working()
            };
            if !working(edit.version_start)
                && !edit.version_end.is_some_and(working)
                && edit.version_end.is_none() != window.is_open()
            {
                return Err(ChangeSetError::CommittedLifecycleMismatch);
            }
            let actual = window.endpoints();
            if retain_starts {
                for (axis, start, at) in [
                    (
                        crate::TemporalAxis::Version,
                        actual.version_start,
                        expected.version_start,
                    ),
                    (
                        crate::TemporalAxis::Git,
                        actual.git_start,
                        expected.git_start,
                    ),
                    (
                        crate::TemporalAxis::Snapshot,
                        actual.snapshot_start,
                        expected.snapshot_start,
                    ),
                ] {
                    if start > at {
                        return Err(crate::TemporalError::Backward {
                            axis,
                            prior: start,
                            next: at,
                        }
                        .into());
                    }
                }
            }
            if !retain_starts {
                let coordinates = if !window.is_open() && edit.version_end.is_some() {
                    // Retirement retains the row's birth coordinates; the operation owns its ends.
                    (actual.version_end, actual.git_end, actual.snapshot_end)
                } else {
                    (
                        actual.version_start,
                        actual.git_start,
                        actual.snapshot_start,
                    )
                };
                let git = expected.git_start;
                if coordinates != (expected.version_start, git, expected.snapshot_start) {
                    return Err(crate::TemporalError::BatchPositionMismatch.into());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::*;
    use crate::artifact::ArtifactRef;
    use crate::ids::NodeIdBuilder;
    use crate::node::NodeCore;
    use crate::snapshot::{Snapshot, SnapshotWindow};

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn position() -> crate::IngestPosition {
        crate::IngestPosition {
            release: crate::ReleasePosition {
                scheme: crate::ReleaseAxisScheme::SemverBitpack,
                value: 1 << 42,
                draft: false,
            },
            git: Some(45),
            snapshot: crate::IngestCount::try_from(2).unwrap(),
        }
    }

    fn node(name: &str) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(name).build(),
                scope: Scope::Artifact(artifact),
                kind: SmolStr::from("code.Function"),
                name: SmolStr::from(name),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: crate::AxisWindows::open(position()).unwrap(),
            enrichment: None,
        }
    }

    fn empty_changeset() -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            position: position(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
        }
    }

    #[test]
    fn well_formed_changeset_validates() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("a"));
        cs.nodes.push(node("b"));
        assert!(cs.validate().is_ok());
    }

    #[test]
    fn one_invalid_node_fails_the_whole_batch() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("a"));
        let mut bad = node("b");
        bad.core.name = SmolStr::default();
        let expected = NodeError::EmptyName {
            id: bad.core.id.clone(),
            kind: bad.core.kind.clone(),
        };
        cs.nodes.push(bad);

        assert_eq!(cs.validate().unwrap_err(), ChangeSetError::Node(expected));
    }

    #[test]
    fn one_invalid_edge_fails_the_whole_batch() {
        use crate::edge::{ConfidenceTier, Edge, EdgeError, EdgeFamily};

        let artifact = artifact();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        let mut cs = empty_changeset();
        // depends_on WITHOUT a relation_kind — family-conditional invariant
        // must reject at the ChangeSet gate, all-or-nothing.
        cs.edges.push(Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: None,
            scope: Scope::Artifact(artifact),
            algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: crate::AxisWindows::open(position()).unwrap(),
            span: None,
        });

        assert_eq!(
            cs.validate().unwrap_err(),
            ChangeSetError::Edge(EdgeError::RelationKindRequired)
        );
    }

    #[test]
    fn evict_file_paths_carries_camino_paths() {
        let mut cs = empty_changeset();
        cs.evict_file_paths.push(Utf8PathBuf::from("src/old.rs"));
        assert_eq!(cs.evict_file_paths.len(), 1);
    }

    #[test]
    fn empty_batch_with_serde_control_char_scope_is_rejected() {
        // EMPTY nodes+edges is the point: item validation has nothing to walk,
        // so only a scope check can catch a hostile routing key.
        let mut wire = serde_json::to_value(empty_changeset()).unwrap();
        wire["scope"]["Artifact"]["artifact_id"] = "a\u{0}b".into();
        let cs: ChangeSet = serde_json::from_value(wire).expect("parses");
        assert!(cs.nodes.is_empty() && cs.edges.is_empty());
        assert_eq!(
            cs.validate().unwrap_err(),
            ChangeSetError::InvalidScope(ModelError::ControlCharacter {
                field: "artifact_id"
            })
        );
    }

    #[test]
    fn empty_batch_with_struct_literal_control_char_scope_is_rejected() {
        let mut cs = empty_changeset();
        cs.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::from("github.com/me/foo"),
            branch: SmolStr::from("ma\u{7f}in"),
        });
        assert_eq!(
            cs.validate().unwrap_err(),
            ChangeSetError::InvalidScope(ModelError::ControlCharacter { field: "branch" })
        );
    }

    #[test]
    fn empty_batch_with_valid_scope_still_validates() {
        // Control: the scope gate must not degrade into "reject empty batches".
        let cs = empty_changeset();
        assert!(cs.nodes.is_empty() && cs.edges.is_empty());
        assert!(cs.validate().is_ok());
    }

    #[test]
    fn scope_fault_outranks_node_fault() {
        let mut cs = empty_changeset();
        cs.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::from("a\u{1b}b"),
            branch: SmolStr::from("main"),
        });
        let mut bad = node("b");
        bad.core.name = SmolStr::default();
        cs.nodes.push(bad);

        assert_eq!(
            cs.validate().unwrap_err(),
            ChangeSetError::InvalidScope(ModelError::ControlCharacter {
                field: "artifact_id"
            })
        );
    }

    #[test]
    fn valid_batch_scope_does_not_shield_a_mixed_item_scope() {
        // Batch scope passes, so only the ITEM check can catch a node carrying
        // a different, invalid ArtifactRef — the mixing the type cannot rule
        // out because its fields are pub.
        let mut cs = empty_changeset();
        let mut mixed = node("a");
        mixed.core.scope = Scope::Artifact(ArtifactRef {
            artifact_id: SmolStr::from("github.com/me/other"),
            branch: SmolStr::from("ma\u{7f}in"),
        });
        cs.nodes.push(mixed);

        assert!(matches!(cs.scope, Scope::Artifact(ref a) if a.validate().is_ok()));
        assert_eq!(
            cs.validate().unwrap_err(),
            ChangeSetError::Node(NodeError::InvalidScope(ModelError::ControlCharacter {
                field: "branch"
            }))
        );
    }

    #[test]
    fn every_row_start_must_match_the_independent_batch_position() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("a"));
        assert!(cs.validate().is_ok());
        for axis in [
            crate::TemporalAxis::Version,
            crate::TemporalAxis::Git,
            crate::TemporalAxis::Snapshot,
        ] {
            let mut mismatched = cs.clone();
            let mut at = position();
            match axis {
                crate::TemporalAxis::Version => at.release.value += 1,
                crate::TemporalAxis::Git => at.git = Some(46),
                crate::TemporalAxis::Snapshot => at.snapshot = at.snapshot.next().unwrap(),
            }
            mismatched.nodes[0].axes = crate::AxisWindows::open(at).unwrap();
            assert_eq!(
                mismatched.validate(),
                Err(ChangeSetError::Temporal(
                    crate::TemporalError::BatchPositionMismatch
                ))
            );
        }
    }

    #[test]
    fn committed_lifecycle_requires_explicit_axes_but_working_closes_do_not_retire_ingest() {
        let mut cs = empty_changeset();
        let mut payload = node("a");
        let first = crate::Snapshot::committed(1).unwrap();
        let second = crate::Snapshot::committed(2).unwrap();
        payload.version = crate::SnapshotWindow::open(first).close(second).unwrap();
        cs.nodes.push(payload);
        assert_eq!(
            cs.validate(),
            Err(ChangeSetError::CommittedLifecycleMismatch)
        );

        let mut retirement = position();
        retirement.snapshot = retirement.snapshot.next().unwrap();
        retirement.git = Some(46);
        cs.nodes[0].axes = crate::AxisWindows::open(position())
            .unwrap()
            .close(retirement, true)
            .unwrap();
        cs.position = retirement;
        assert!(cs.validate().is_ok());
        assert_eq!(
            cs.nodes[0].axes.endpoints().snapshot_start,
            position().snapshot.value()
        );
        let mut wrong_operation = cs.clone();
        wrong_operation.position.git = Some(47);
        assert_eq!(
            wrong_operation.validate(),
            Err(ChangeSetError::Temporal(
                crate::TemporalError::BatchPositionMismatch
            ))
        );
        cs.nodes[0].version = crate::SnapshotWindow::open(first);
        assert_eq!(
            cs.validate(),
            Err(ChangeSetError::CommittedLifecycleMismatch)
        );

        cs.position = position();
        cs.nodes[0].axes = crate::AxisWindows::open(position()).unwrap();
        let working = crate::Snapshot::working(1, 1).unwrap();
        cs.nodes[0].version = crate::SnapshotWindow::open(first).close(working).unwrap();
        assert!(
            cs.validate().is_ok(),
            "working close does not retire a full ingest"
        );
        cs.nodes[0].version = crate::SnapshotWindow::open(working)
            .close(crate::Snapshot::working(1, 2).unwrap())
            .unwrap();
        assert!(
            cs.validate().is_ok(),
            "working history retains its ingest coordinates"
        );
    }

    #[test]
    fn retirement_preserves_mixed_age_starts_at_one_operation_position() {
        let mut cs = empty_changeset();
        let first = position();
        let mut second = first;
        second.release.value += 1;
        second.git = Some(46);
        second.snapshot = second.snapshot.next().unwrap();
        let mut operation = second;
        operation.release.value += 1;
        operation.git = Some(47);
        operation.snapshot = crate::IngestCount::try_from(9).unwrap();
        cs.position = operation;
        for (name, birth) in [("first", first), ("second", second)] {
            let mut row = node(name);
            row.axes = crate::AxisWindows::open(birth)
                .unwrap()
                .close(operation, true)
                .unwrap();
            row.version = crate::SnapshotWindow::open(crate::Snapshot::committed(1).unwrap())
                .close(crate::Snapshot::committed(3).unwrap())
                .unwrap();
            cs.nodes.push(row);
        }
        assert!(cs.validate().is_ok());
        assert_eq!(
            cs.nodes[0].axes.endpoints().snapshot_start,
            first.snapshot.value()
        );
        assert_eq!(
            cs.nodes[1].axes.endpoints().snapshot_start,
            second.snapshot.value()
        );
        assert_eq!(cs.position, operation);
    }

    #[test]
    fn enrichment_retains_old_axes_without_weakening_ingest_validation() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("old"));
        cs.position.snapshot = cs.position.snapshot.next().unwrap();
        cs.position.git = Some(46);
        cs.position.release.value += 1;
        let retained = cs.nodes[0].axes;
        assert_eq!(
            cs.validate(),
            Err(ChangeSetError::Temporal(
                crate::TemporalError::BatchPositionMismatch
            ))
        );
        assert!(cs.validate_enrichment_payload().is_ok());
        assert_eq!(cs.nodes[0].axes, retained);
        assert_eq!(cs.position.snapshot.value(), 3);
        cs.nodes[0].version.version_end = Some(crate::Snapshot::committed(2).unwrap());
        assert_eq!(
            cs.validate_enrichment_payload(),
            Err(ChangeSetError::CommittedLifecycleMismatch)
        );
        cs.nodes[0].version.version_end = None;
        cs.position.git = Some(crate::OPEN_END);
        assert!(matches!(
            cs.validate_enrichment_payload(),
            Err(ChangeSetError::Temporal(
                crate::TemporalError::InvalidPosition { .. }
            ))
        ));
    }

    #[test]
    fn empty_batch_still_rejects_an_invalid_position() {
        let mut cs = empty_changeset();
        cs.position.git = Some(crate::OPEN_END);
        assert_eq!(
            cs.validate(),
            Err(ChangeSetError::Temporal(
                crate::TemporalError::InvalidPosition {
                    axis: crate::TemporalAxis::Git,
                    value: crate::OPEN_END,
                }
            ))
        );
    }

    #[test]
    fn work_changeset_wire_contract_is_typed_or_explicitly_domain_tagged() {
        let edit = Snapshot::committed(3).unwrap();
        let window = SnapshotWindow::open(edit);
        let mut row = node("work-row");
        row.core.kind = "work.comment".into();
        row.version = window;
        row.axes = crate::WorkEditPosition::windows(window).unwrap();
        let work = ChangeSet {
            scope: Scope::Artifact(artifact()),
            position: crate::WorkEditPosition { edit },
            evict_file_paths: Vec::new(),
            nodes: vec![row],
            edges: Vec::new(),
        };
        work.validate().unwrap();
        let typed = serde_json::to_value(&work).unwrap();
        assert_eq!(typed["position"], serde_json::json!({"edit": edit}));
        assert_eq!(
            serde_json::from_value::<ChangeSet<crate::WorkEditPosition>>(typed.clone()).unwrap(),
            work
        );
        assert!(serde_json::from_value::<ChangeSet>(typed.clone()).is_err());
        assert!(
            serde_json::from_value::<ChangeSet<crate::OperationPosition>>(typed.clone()).is_err()
        );
        let mut missing_edit = typed;
        missing_edit["position"]
            .as_object_mut()
            .unwrap()
            .remove("edit");
        assert!(
            serde_json::from_value::<ChangeSet<crate::WorkEditPosition>>(missing_edit).is_err()
        );

        let operation = work.into_operation();
        let tagged = serde_json::to_value(&operation).unwrap();
        assert_eq!(tagged["position"]["domain"], "work_edit");
        assert_eq!(
            serde_json::from_value::<ChangeSet<crate::OperationPosition>>(tagged.clone()).unwrap(),
            operation
        );
        let mut missing_tag = tagged.clone();
        missing_tag["position"]
            .as_object_mut()
            .unwrap()
            .remove("domain");
        assert!(
            serde_json::from_value::<ChangeSet<crate::OperationPosition>>(missing_tag).is_err()
        );
        let mut wrong_domain = tagged;
        wrong_domain["position"]["domain"] = "corpus".into();
        assert!(
            serde_json::from_value::<ChangeSet<crate::OperationPosition>>(wrong_domain).is_err()
        );
    }

    #[test]
    fn changeset_serde_round_trips() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("a"));
        cs.evict_file_paths.push(Utf8PathBuf::from("src/old.rs"));

        let json = serde_json::to_string(&cs).unwrap();
        let back: ChangeSet = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cs);
    }
}
