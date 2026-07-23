//! Real (non-mocked) domain-value fixture builders for
//! [`crate::contract::storage_contract_suite`].
//!
//! These build genuine `hylla-model` values (real `ArtifactRef`/`NodeId`
//! construction, real validation) rather than a fake/stubbed stand-in for a
//! `Storage` adapter's input — the storage contract suite is a port-level
//! test, so "real data" here means well-formed domain objects, not ingested
//! source bytes (that is `hylla-ingest`'s job, exercised with real bage
//! parsing in its own crate).

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};

/// A stable fixture artifact identity every contract-suite check can reuse.
///
/// Uses `ArtifactRef::new` (never a struct literal) so the fixture itself
/// exercises the real non-empty-field validation every production caller
/// goes through.
pub fn test_artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/contract-suite-fixture", "main")
        .expect("fixture artifact_id/branch are non-empty by construction")
}

/// Builds one well-formed [`Node`] under `artifact`, named `segment`, opened
/// at `version`.
///
/// `locator: None` deliberately — this is a storage-port fixture, not a
/// byte-addressability fixture, and `hylla_model::node` already proves
/// `None` is a valid locator state (non-byte-addressable content, SPEC
/// §6.6).
pub fn make_node(artifact: &ArtifactRef, segment: &str, version: i64) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
        },
        version: SnapshotWindow::open(Snapshot::new(version)),
        enrichment: None,
    }
}

/// Builds a BYTE-ADDRESSABLE node under `artifact`: like [`make_node`] but
/// carrying a [`Locator`] whose `region_hash` anchors `region_hex`, opened at
/// the packed snapshot `snapshot`.
///
/// The GDD working-band advance contract (`Storage::advance_working`) needs a
/// located row to CAS its `region_hash` against — a `locator: None` node has no
/// anchor — so the port-level working-advance check seeds through this builder.
pub fn make_located_node(
    artifact: &ArtifactRef,
    segment: &str,
    snapshot: i64,
    region_hex: &str,
) -> Node {
    let mut node = make_node(artifact, segment, snapshot);
    node.core.locator = Some(Locator {
        file_path: String::from("src/lib.rs").into(),
        start_byte: 0,
        end_byte: 10,
        start_line: 1,
        start_col: 0,
        end_line: 1,
        end_col: 10,
        region_hash: HashHex::parse(region_hex).expect("valid region_hash hex"),
        file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid raw-hash hex"),
        file_norm_hash: HashHex::parse("eff696b098387009").expect("valid norm-hash hex"),
    });
    node.core.content = Some(segment.to_string());
    node
}

/// Builds an intentionally-invalid node (empty `name`) for the
/// apply-atomicity check — every node in a batch except this one is
/// well-formed, so the assertion is that the WHOLE batch is rejected.
pub fn make_invalid_node(artifact: &ArtifactRef, segment: &str, version: i64) -> Node {
    let mut node = make_node(artifact, segment, version);
    node.core.name = Default::default();
    node
}

/// Builds `count` distinct, well-formed nodes under `artifact` at `version` —
/// the >100-row fixture the NO-SILENT-CAP check drains in full.
pub fn make_many_nodes(artifact: &ArtifactRef, count: usize, version: i64) -> Vec<Node> {
    (0..count)
        .map(|i| make_node(artifact, &format!("fn_{i}"), version))
        .collect()
}

/// Wraps `nodes` into the sole atomic write batch `Storage::apply` accepts,
/// with no evictions and no edges — the contract suite only needs node
/// semantics; edge coverage lives in each adapter's own tests.
pub fn make_changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}
