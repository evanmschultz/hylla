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

/// The COMPLETE `models.embed_content` declaration plus the provider route it
/// names, routed at `base_url`.
///
/// Every ingest/serve surface rejects a PARTIAL entry — each absent leaf is its
/// own typed reject, never a Hylla-chosen value — so a test cascade that
/// declares less than the whole entry fails at resolution, not at use. Pair with
/// [`crate::fixture_server::spawn_fixture_server`] for a route reachable without
/// a network.
///
/// `auth_mode = "none"`: no key variable is named, so no fixture ever depends on
/// a secret or on ambient env.
///
/// Both outbound bounds are DECLARED: Hylla mints no timeout, and an omitted
/// bound is a reject rather than an unbounded client.
///
/// # Panics
/// When `base_url` carries a `"` or `\`, which a TOML basic string cannot hold
/// verbatim — emitting malformed TOML would surface far from its cause.
pub fn embed_content_declaration(base_url: &str) -> String {
    assert!(
        !base_url.contains(['"', '\\']),
        "base_url is emitted as a TOML basic string: {base_url}"
    );
    format!(
        "[models.embed_content]\n\
         model = \"fixture/text-embedding-fixture\"\n\
         embedding_dim = 8\n\
         max_input_tokens = 8192\n\
         margin = 0\n\
         tokenizer = \"cl100k_base\"\n\
         fallback_policy = \"split\"\n\
         \n\
         [providers.fixture]\n\
         base_url = \"{base_url}\"\n\
         auth_mode = \"none\"\n\
         timeout_ms = 30000\n\
         connect_timeout_ms = 5000\n"
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Leaf presence is the assertable half here. RESOLUTION is NOT asserted:
    /// this crate depends on neither `hylla-config` nor `hylla-ingest`, and a
    /// hand-rolled parser would prove a fixture against itself rather than
    /// against the production resolver — the consuming crates own that.
    #[test]
    fn declaration_carries_every_leaf_the_resolver_rejects_the_absence_of() {
        let toml = embed_content_declaration("http://127.0.0.1:1/v1");
        for leaf in [
            "[models.embed_content]",
            "model = ",
            "embedding_dim = ",
            "max_input_tokens = ",
            "margin = ",
            "tokenizer = ",
            "fallback_policy = ",
            "[providers.fixture]",
            "base_url = \"http://127.0.0.1:1/v1\"",
            "timeout_ms = ",
            "connect_timeout_ms = ",
        ] {
            assert!(toml.contains(leaf), "missing {leaf} in:\n{toml}");
        }
    }

    /// A fixture that named a key variable would make every consumer depend on
    /// ambient env and put a secret one edit away.
    #[test]
    fn declaration_names_no_secret() {
        let toml = embed_content_declaration("http://127.0.0.1:1/v1");
        assert!(toml.contains("auth_mode = \"none\""), "{toml}");
        assert!(!toml.contains("key_env_var"), "{toml}");
        assert!(!toml.contains("api_key"), "{toml}");
    }

    #[test]
    #[should_panic(expected = "TOML basic string")]
    fn a_base_url_unrepresentable_in_a_basic_string_fails_loud() {
        let _ = embed_content_declaration("http://127.0.0.1:1/\"v1");
    }
}
