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
pub struct ChangeSet {
    /// The scope this batch writes into.
    pub scope: Scope,
    /// File paths whose previously-ingested nodes this same atomic write
    /// evicts (closes out) — e.g. a file deleted or fully re-parsed since the
    /// last ingest. Eviction closes the open NODE windows under each path and
    /// the open EDGE windows incident to the nodes it retires; in an evicting
    /// batch, an ingest-owned outbound edge that a re-stated node no longer
    /// declares closes too, while an edge another surface authored survives
    /// (the `eviction_*` cases in `hylla-test-support`'s storage contract).
    /// A batch closes one open edge of a node it does not restate by carrying
    /// that edge closed, from its open row's own start: the row closes in
    /// place, evicting or not, and the node's other edges stay as they are.
    /// This does not make a dangling edge impossible: a batch may still add an
    /// edge to an endpoint that never existed, so reads keep filtering edges
    /// whose endpoint is absent at HEAD.
    ///
    /// Each path selects, in the artifact scope, the open rows located at that
    /// file, the row whose id is the path's id and the rows whose ids nest
    /// under it, and the same two in the path's content-anchor id family
    /// (`evict_id_bounds`). So the id path of a row with no locator, such as
    /// a `deps.Package` id under its artifact, evicts that row and its id
    /// children, and any row located at a file of that exact path.
    pub evict_file_paths: Vec<Utf8PathBuf>,
    /// Nodes to upsert.
    pub nodes: Vec<Node>,
    /// Edges to upsert.
    pub edges: Vec<Edge>,
}

impl ChangeSet {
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
        if let Scope::Artifact(a) = &self.scope {
            a.validate().map_err(ChangeSetError::InvalidScope)?;
        }
        validate_all(self.nodes.iter())?;
        validate_all(self.edges.iter())?;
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
            enrichment: None,
        }
    }

    fn empty_changeset() -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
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
        let cs: ChangeSet = serde_json::from_str(
            "{\"scope\":{\"Artifact\":{\"artifact_id\":\"a\\u0000b\",\"branch\":\"main\"}},\
             \"evict_file_paths\":[],\"nodes\":[],\"edges\":[]}",
        )
        .expect("parses");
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
    fn changeset_serde_round_trips() {
        let mut cs = empty_changeset();
        cs.nodes.push(node("a"));
        cs.evict_file_paths.push(Utf8PathBuf::from("src/old.rs"));

        let json = serde_json::to_string(&cs).unwrap();
        let back: ChangeSet = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cs);
    }
}
