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
    /// that edge closed, from its open row's own start, and the node's other
    /// edges stay as they are. The ingest checkpoint path (a candidate with a
    /// declared version) closes such a row in place. A plain apply takes its
    /// batch version from the largest row start, so a batch of only closing
    /// rows with evictions is not a shape any caller sends and is not
    /// supported.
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

/// Structural-ingest-OWNED OUTBOUND edge kinds — the `(edge_family, relation_kind)`
/// pairs a structural re-ingest RE-EMITS from nodes it re-states (code/doc/chunk
/// file+decl nodes AND `deps.Package` nodes), so a non-restated one is a genuine
/// DROP the readded-open incident close must retire. `""` relation_kind = the
/// family's null verb ([`EdgeFamily::Contains`](crate::EdgeFamily::Contains)).
///
/// SINGLE SOURCE for the readded-open ownership gate (no scattered literals),
/// and for the hylla-ingest keep step (`unchanged.rs`): a node it keeps closes
/// a dropped outbound edge in place only of a kind listed here, so a kept node
/// and a restated one end with the same open edges.
/// Each IN pair has a test that a dropped edge of it closes: the port contract
/// tests in hylla-test-support `contract.rs` (both backends), and
/// `a_reingest_that_drops_a_doc_link_closes_its_edge` in hylla-storage-sqlite
/// `apply.rs` for `links-to`. A new pair gets such a test.
///
/// # COMPLETENESS — EXHAUSTIVE classification of EVERY outbound
/// `(edge_family, relation_kind)` any structural-ingest-folded surface authors FROM
/// a node a re-ingest re-states. Silent omission of a re-emitted kind = this EXACT
/// bug class (stale edge left OPEN at HEAD after a re-ingest drops it).
///
/// IN (re-emitted each ingest from a re-stated node ⇒ a drop must retire):
/// - `("contains","")` — code/doc/chunk `Contains` (builder `code.rs`, `doc.rs`,
///   `chunk.rs`, `docload.rs`), authored FROM the file/parent node.
/// - `("depends_on","imports")` — cross-file import edges (builder `code.rs`),
///   authored FROM the file node.
/// - `("depends_on","references")` — language-server edges (hylla-ingest `lsp/`):
///   from a body-less container declaration to the body another file holds
///   (`bodies.rs`), and from a unit to another unit of its own file that one of
///   its imported names reaches (`imports.rs`). Both are re-asked every ingest.
/// - `("depends_on", "calls"|"implements"|"re-exports")` — language-server edges
///   (hylla-ingest `lsp/`), authored FROM a unit, type or re-exporting node every
///   ingest re-states and re-asked every ingest: an answer that no longer comes is
///   a drop.
/// - `("depends_on","depends_on")` — within-corpus lockfile dep edges (hylla-deps
///   `nav.rs` `DEPENDS_ON_KIND`, folded via `surfaces/lockfile` into the SAME
///   evicting `apply`), authored FROM a `deps.Package` node. Its id holds the
///   version, so it is the same id only while that version stays locked. A
///   cargo-update re-ingest that keeps package X at its version re-states X
///   (same `dep_package_id` ⇒ `readded_present`) while the lockfile DROPS
///   X→Y-old, so that stale `depends_on` closes here; a package whose version
///   moved is a new node, and the old one closes when the ingest evicts its id
///   path. Falsifier-safe: the lockfile walker re-states ALL current dep
///   edges each ingest, so the batch-restatement skip protects the live ones.
/// - `("depends_on","links-to")` — Markdown link edges (hylla-ingest
///   `doc_links.rs`), authored FROM the doc block that holds the link. Every
///   ingest reads the links from the file's bytes again, so a link no longer
///   there is a drop.
///
/// EXCLUDED (a re-ingest never re-states these ⇒ they MUST survive; true reason each):
/// - `("depends_on","renamed-to")` — no ingest writes it: an id is its path, so a
///   rename closes the old node and opens a new one. A stored row of the kind runs
///   FROM an old id no re-ingest re-states: the re-ingest of its file evicts that
///   id, and `close_incident_edges` (hylla-storage-sqlite `apply.rs`) closes the
///   row with every other edge of an evicted node.
/// - `("depends_on", "retracts"|"corrects"|"concern"|"reinstates")` — retraction verb
///   edges (`retraction/apply.rs`), authored FROM an `external.RetractionNotice` node
///   in the retraction pipeline's OWN `apply`; a structural code/doc re-ingest never
///   re-states a notice node (never `readded_present` here). Cross-surface, must survive.
/// - `("depends_on","flags")` — dep-drift / SARIF finding edges (hylla-deps `join.rs`,
///   hylla-checks), authored FROM a `deps.Finding`/finding node in a separate JOIN
///   landing pass; never re-stated by a structural re-ingest.
/// - concept `expresses`/`analogous-to` (hylla-concept) — cross-surface, authored FROM
///   concept nodes a structural ingest never re-states.
/// - `defines_value_of` (any verb) — NOT EMITTED by any ingest surface yet; adding an
///   emitter FROM a re-stated node must revisit this const.
///
/// WHY an allowlist and not the `algo_provenance` column: structural ingest spreads
/// its edges across MANY provenance namespaces (`hylla-ingest.*`, `retraction-ingest@*`,
/// `structural-ingest@*`, `hylla-deps@*`) with version suffixes, so no single
/// provenance prefix cleanly separates ingest-owned from cross-surface — the schema
/// has NO usable single ownership discriminator column. A dedicated
/// edge-owner/surface discriminator COLUMN on `edges` would retire this const.
///
/// MAINTENANCE INVARIANT: any NEW ingest-folded outbound `(edge_family,
/// relation_kind)` emitted FROM a re-stated node ⇒ MUST be classified here — added to
/// the IN list, or documented EXCLUDED above with its true survival reason. Silent
/// omission leaves a dropped edge open, or closes an edge another surface owns.
pub const INGEST_OWNED_OUTBOUND_KINDS: &[(&str, &str)] = &[
    ("contains", ""),
    ("depends_on", "imports"),
    ("depends_on", "references"),
    ("depends_on", "calls"),
    ("depends_on", "implements"),
    ("depends_on", "re-exports"),
    ("depends_on", "depends_on"),
    ("depends_on", crate::edge::LINKS_TO_VERB),
];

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
            position: None,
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
