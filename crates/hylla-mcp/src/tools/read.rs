//! `hylla_node_full` — full detail for a single node, scope-filtered.
//!
//! A direct id lookup bypasses `hylla-search`'s ranking entirely (a caller
//! already has an exact id, from a prior search/nav hit). It is a thin wrapper
//! over the authority-bounded [`super::search::read_node_at`](crate::tools::search::read_node_at) (the node + its
//! window read AS OF the pin, the latest when none is given) plus the
//! visibility gate every read tool in this crate applies.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{ToolError, read_node_at, visible};
use crate::HyllaServer;

/// Wire params for `hylla_node_full`.
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeFullParams {
    /// The exact node id to look up (as returned by `hylla_search`/
    /// `hylla_graph_nav`).
    pub id: String,
    /// The bound artifact this lookup reads — MANDATORY authority; the read is
    /// artifact/branch/snapshot-pinned before storage.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin the node is read AS OF, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
    /// Resume the same node at the snapshot of the preceding page.
    #[serde(default)]
    pub cursor: Option<String>,
}

/// A locator's byte/line span, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LocatorDto {
    /// Repo-relative path of the file this locator points into.
    pub file_path: String,
    /// Start of the span, 0-based UTF-8 byte offset.
    pub start_byte: u64,
    /// End of the span, 0-based UTF-8 byte offset, exclusive.
    pub end_byte: u64,
    /// Start line, 1-based.
    pub start_line: u32,
    /// End line, 1-based.
    pub end_line: u32,
}

/// `hylla_node_full` output: everything a caller can see about one node
/// under the current scope binding.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NodeFullOutput {
    /// The snapshot read, which can be later than this row's start.
    pub read_at: i64,
    /// More than one means the locator and source cover the whole split function.
    pub piece_count: usize,
    /// Physical node ids in source order. An unsplit node lists only itself.
    pub piece_ids: Vec<String>,
    /// Why the stored function source could not be returned safely.
    pub content_unavailable: Option<String>,
    /// The node's id.
    pub id: String,
    /// Structural kind (e.g. `code.Function`).
    pub kind: String,
    /// Human-readable display name.
    pub name: String,
    /// Byte-range locator, if the node is byte-addressable (`None` for
    /// non-byte-addressable content like PDF/EPUB pages).
    pub locator: Option<LocatorDto>,
    /// Stored text or a function's source assembled from its pinned file pieces.
    pub content: Option<String>,
    /// Number of UTF-8 bytes in the complete text.
    pub total_bytes: usize,
    /// Bytes after this page.
    pub remaining_bytes: usize,
    /// More source follows this page.
    pub truncated: bool,
    /// Pass back as `cursor` with the same id to read the next page.
    pub next_cursor: Option<String>,
    /// The snapshot this row became current at.
    pub snapshot_start: i64,
    /// The snapshot this row stopped being current at, or `None` if it is
    /// still HEAD.
    pub snapshot_end: Option<i64>,
    /// `enrichment_status` if this node has been enriched or marked
    /// ineligible, `None` if it hasn't reached the enrichment pipeline yet.
    pub enrichment_status: Option<String>,
    /// This node's grounded summary prose, once `enrichment_status` is
    /// `enriched`.
    pub summary: Option<String>,
    /// `true` when a structural-only ingest wrote this node: its content has
    /// NO embedding, so vector search cannot find it by meaning, and ingest
    /// wrote no summary for it.
    pub structural_only: bool,
}

#[tool_router(router = read_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Full detail for a single node, by exact id.
    #[tool(
        name = "hylla_node_full",
        description = "Full detail for a single node by exact id, scope-filtered."
    )]
    async fn hylla_node_full_tool(
        &self,
        Parameters(params): Parameters<NodeFullParams>,
    ) -> Result<Json<NodeFullOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_node_full")?;
        self.run_node_full(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    /// `pub(crate)` so cross-module integration tests (D-INT, `tools::gdd`) can
    /// drive the REAL bound read-tool body — `resolve_authority` pin + pinned
    /// `read_node_at` + visibility gate — rather than a raw `storage().nodes()`
    /// read that bypasses the authority ceiling this funnel enforces.
    pub(crate) async fn run_node_full(
        &self,
        params: NodeFullParams,
    ) -> Result<NodeFullOutput, ToolError> {
        // Authority mandatory: the node + its window are read AS OF the resolved
        // pin (`bounded.at`) within the bound artifact scope — a HEAD `get_node`
        // would ignore the pin and leak a later-band or working-band row.
        let mut bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let id = super::search::parse_node_id(params.id.clone());
        let mut position = hylla_search::analytics::function_text::SourcePosition::resolve(
            id.as_str(),
            &self.source_cursors,
            hylla_model::Snapshot::new(super::link::read_at(bounded.at)),
            params.cursor.as_deref(),
        )?;
        bounded.at = position.at();

        let mut node = match read_node_at(self.storage(), &scope, &id, bounded.at).await {
            Err(missing @ ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                match read_node_at(self.storage(), &scope, &id.piece(0), bounded.at).await {
                    Ok(first) => first,
                    Err(ToolError::Storage(hylla_storage::StorageError::NodeNotFound {
                        ..
                    })) => return Err(missing),
                    Err(other) => return Err(other),
                }
            }
            result => result?,
        };
        let language = hylla_ingest::router::node_language(&node.core);
        if !visible(self.scope(), node.core.kind.as_str(), language) {
            return Err(ToolError::NodeNotVisible { id: params.id });
        }
        let source = hylla_search::analytics::function_text::fill_function_text(
            self.storage(),
            bounded.at,
            &mut node,
            |kind| visible(self.scope(), kind, language),
            hylla_gdd::text_units::hash_region,
        )
        .await?;
        let pieces = source.pieces;
        position.bind(&node.core.id, &pieces)?;

        if node.core.id != id && pieces.is_empty() {
            return Err(hylla_storage::StorageError::NodeNotFound { scope, id }.into());
        }
        let (total_bytes, remaining_bytes, next_cursor) = if source.unavailable.is_some() {
            (0, 0, None)
        } else {
            position.page(&mut node.core.content)?
        };
        Ok(NodeFullOutput {
            content_unavailable: source.unavailable,
            total_bytes,
            remaining_bytes,
            truncated: next_cursor.is_some(),
            next_cursor,
            piece_count: pieces.len().max(1),
            piece_ids: if pieces.is_empty() {
                vec![node.core.id.to_string()]
            } else {
                pieces.iter().map(ToString::to_string).collect()
            },
            read_at: super::link::read_at(bounded.at),
            id: node.core.id.to_string(),
            kind: node.core.kind.to_string(),
            name: node.core.name.to_string(),
            locator: node.core.locator.map(|l| LocatorDto {
                file_path: l.file_path.to_string(),
                start_byte: l.start_byte,
                end_byte: l.end_byte,
                start_line: l.start_line,
                end_line: l.end_line,
            }),
            content: node.core.content,
            snapshot_start: node.version.snapshot_start.value(),
            snapshot_end: node.version.snapshot_end.map(|v| v.value()),
            structural_only: node.core.structural_only,
            summary: node
                .enrichment
                .as_ref()
                .filter(|e| e.status == hylla_model::EnrichmentStatus::Enriched)
                .map(|e| e.summary.clone()),
            enrichment_status: node.enrichment.map(|e| match e.status {
                hylla_model::EnrichmentStatus::Enriched => "enriched".to_string(),
                hylla_model::EnrichmentStatus::EnrichmentIneligible => {
                    "enrichment_ineligible".to_string()
                }
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, HashHex, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage::WorkingAdvance;
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::make_located_node;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;
    use crate::authority::{AuthorityBinding, VersionPin};

    /// The wire keys of `NodeFullOutput` are `snapshot_start` / `snapshot_end`
    /// in the serialized value and in the published schema.
    #[test]
    fn node_full_output_names_its_snapshot_wire_keys() {
        let out = NodeFullOutput {
            read_at: 4,
            piece_count: 1,
            piece_ids: vec!["n".to_owned()],
            content_unavailable: None,
            total_bytes: 0,
            remaining_bytes: 0,
            truncated: false,
            next_cursor: None,
            id: "n".to_owned(),
            kind: "code.Function".to_owned(),
            name: "f".to_owned(),
            locator: None,
            content: None,
            snapshot_start: 3,
            snapshot_end: Some(5),
            enrichment_status: None,
            summary: None,
            structural_only: false,
        };
        let value = serde_json::to_value(&out).expect("serialize");
        let object = value.as_object().expect("object");
        assert_eq!(object["snapshot_start"], 3);
        assert_eq!(object["snapshot_end"], 5);
        assert!(!object.contains_key("version_start"));
        assert!(!object.contains_key("version_end"));

        let schema = serde_json::to_value(schemars::schema_for!(NodeFullOutput)).expect("schema");
        let properties = schema["properties"].as_object().expect("properties");
        assert!(properties.contains_key("snapshot_start"));
        assert!(properties.contains_key("snapshot_end"));
        assert!(!properties.contains_key("version_start"));
        assert!(!properties.contains_key("version_end"));
    }

    /// xxHash64-shaped `region_hash` a first-edit working advance anchors on.
    const REGION_HEX: &str = "ef46db3751d8e999";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-read-fixture", "main").unwrap()
    }

    /// Full-authority `node_full` params pinned to `pin`.
    fn params_at(id: &str, artifact: &ArtifactRef, pin: &str) -> NodeFullParams {
        NodeFullParams {
            cursor: None,
            id: id.into(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        }
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        node_at(
            artifact,
            segment,
            kind,
            name,
            Snapshot::committed(1).unwrap(),
        )
    }

    fn node_at(
        artifact: &ArtifactRef,
        segment: &str,
        kind: &str,
        name: &str,
        snap: Snapshot,
    ) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(snap),
            enrichment: None,
            position: None,
        }
    }

    async fn server_with(target: Node, scope: ScopeBinding) -> HyllaServer {
        server_with_bands(vec![target], scope).await
    }

    /// Applies each node in its OWN changeset (forward-only per artifact+branch)
    /// so a fixture can span multiple committed bands and branches.
    async fn server_with_bands(nodes: Vec<Node>, scope: ScopeBinding) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for n in nodes {
            let node_scope = n.core.scope.clone();
            storage
                .apply(ChangeSet {
                    scope: node_scope,
                    evict_file_paths: Vec::new(),
                    nodes: vec![n],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        HyllaServer::new(scope, Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_node_full_reads_only_the_requested_payload() {
        let artifact = artifact();
        let storage = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
        storage.ensure_schema().await.unwrap();
        let target = node(&artifact, "z.rs", "code.Function", "Last");
        let id = target.core.id.to_string();
        storage
            .apply(ChangeSet {
                scope: target.core.scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![node(&artifact, "a.rs", "code.Function", "First"), target],
                edges: Vec::new(),
            })
            .await
            .unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let before = storage.reader_payload_row_count();
        let out = server
            .run_node_full(params_at(&id, &artifact, "@LATEST"))
            .await
            .unwrap();
        assert_eq!(out.id, id);
        assert_eq!(storage.reader_payload_row_count() - before, 1);
    }

    #[tokio::test]
    async fn hylla_node_full_returns_the_node_by_exact_id() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Function", "DoThing");
        let target_id = target.core.id.clone();
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let out = server
            .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("node_full");

        assert_eq!(out.id, target_id.to_string());
        assert_eq!(out.kind, "code.Function");
        assert_eq!(out.name, "DoThing");
        assert_eq!(out.snapshot_start, Snapshot::committed(1).unwrap().value());
        assert_eq!(out.snapshot_end, None);
    }

    #[tokio::test]
    async fn hylla_node_full_surfaces_a_pages_stored_content_text() {
        let artifact = artifact();
        let mut target = node(&artifact, "doc.pdf/0", "doc.Page", "page-0");
        target.core.content = Some("the extracted page body text".to_string());
        let target_id = target.core.id.clone();
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let out = server
            .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("node_full");

        assert_eq!(out.content.as_deref(), Some("the extracted page body text"));
    }

    /// A node a structural-only ingest wrote says so on the read;
    /// one an embedding ingest wrote says it is not.
    #[tokio::test]
    async fn hylla_node_full_states_whether_a_node_is_structural_only() {
        let artifact = artifact();
        for labelled in [true, false] {
            let mut target = node(&artifact, "lib.rs/f", "code.Function", "f");
            target.core.structural_only = labelled;
            let target_id = target.core.id.clone();
            let server = server_with(target, ScopeBinding::unrestricted()).await;
            let out = server
                .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
                .await
                .expect("node_full");
            assert_eq!(out.structural_only, labelled);
        }
    }

    #[tokio::test]
    async fn hylla_node_full_surfaces_an_enriched_nodes_summary_text() {
        let artifact = artifact();
        let mut target = node(&artifact, "target.rs", "code.Function", "DoThing");
        target.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "Parses the input buffer into tokens.".to_string(),
        });
        let target_id = target.core.id.clone();
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let out = server
            .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("node_full");

        assert_eq!(
            out.summary.as_deref(),
            Some("Parses the input buffer into tokens.")
        );
        assert_eq!(out.enrichment_status.as_deref(), Some("enriched"));
    }

    #[tokio::test]
    async fn hylla_node_full_rejects_a_kind_outside_the_scope_binding() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Class", "Hidden");
        let target_id = target.core.id.clone();
        let mut scope = ScopeBinding::unrestricted();
        scope.kinds_deny = std::collections::HashSet::from([String::from("code.Class")]);
        let server = server_with(target, scope).await;

        let err = server
            .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect_err("a denied kind must not be visible");
        assert!(matches!(err, ToolError::NodeNotVisible { .. }));
    }

    #[tokio::test]
    async fn hylla_node_full_propagates_node_not_found_for_a_missing_id() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Function", "DoThing");
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let missing_id = super::super::search::parse_node_id("does-not-exist");
        let err = server
            .run_node_full(params_at(&missing_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect_err("a missing id must fail, never a zero-value node");
        assert!(matches!(
            err,
            ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
        ));
    }

    /// A request with no pin reads the latest — the open windows. A
    /// node a later band closed is gone and its successor is there, exactly as
    /// an explicit `@LATEST` answers.
    #[tokio::test]
    async fn hylla_node_full_without_a_pin_reads_the_latest() {
        let artifact = artifact();
        let old = node_at(
            &artifact,
            "same.rs",
            "code.Function",
            "Old",
            Snapshot::committed(1).unwrap(),
        );
        let new = node_at(
            &artifact,
            "same.rs",
            "code.Function",
            "New",
            Snapshot::committed(2).unwrap(),
        );
        let id = old.core.id.clone();
        // Applying `new` at band 2 closes `old`'s window.
        let server = server_with_bands(vec![old, new], ScopeBinding::unrestricted()).await;

        let params = serde_json::from_value::<NodeFullParams>(serde_json::json!({
            "id": id.to_string(),
            "artifact_id": artifact.artifact_id.to_string(),
            "branch": artifact.branch.to_string(),
        }))
        .expect("version_pin is optional");
        assert_eq!(params.version_pin, None);
        let latest = server.run_node_full(params).await.expect("unpinned read");
        assert_eq!(latest.name, "New");
        assert_eq!(latest.snapshot_end, None, "only an open window answers");

        let explicit = server
            .run_node_full(params_at(&id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("explicit @LATEST");
        assert_eq!(explicit.name, latest.name);
        assert_eq!(explicit.snapshot_start, latest.snapshot_start);

        let pinned = server
            .run_node_full(params_at(&id.to_string(), &artifact, "snapshot:1000000"))
            .await
            .expect("an explicit historical pin still works");
        assert_eq!(pinned.name, "Old");
    }

    /// A bound spawn whose ceiling sits behind HEAD reads its ceiling when no
    /// pin is given: the band-1 node answers, the band-2 node does not exist
    /// there, and an explicit `@LATEST` past the ceiling still refuses by name.
    #[tokio::test]
    async fn hylla_node_full_without_a_pin_reads_a_bound_ceiling_never_past_it() {
        let artifact = artifact();
        let n1 = node_at(
            &artifact,
            "one.rs",
            "code.Function",
            "One",
            Snapshot::committed(1).unwrap(),
        );
        let n2 = node_at(
            &artifact,
            "two.rs",
            "code.Function",
            "Two",
            Snapshot::committed(2).unwrap(),
        );
        let id = n1.core.id.clone();
        let late = n2.core.id.clone();
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            version_range: None,
            identity: None,
        };
        let scope = ScopeBinding::unrestricted().with_authority(Some(binding));
        let server = server_with_bands(vec![n1, n2], scope).await;
        let unpinned = |node: &str| NodeFullParams {
            version_pin: None,
            ..params_at(node, &artifact, "@LATEST")
        };

        server
            .run_node_full(unpinned(id.as_str()))
            .await
            .expect("no pin reads the bound ceiling");
        let err = server
            .run_node_full(unpinned(late.as_str()))
            .await
            .expect_err("the band-2 node is past the ceiling");
        assert!(matches!(
            err,
            ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
        ));

        let err = server
            .run_node_full(params_at(id.as_str(), &artifact, "@LATEST"))
            .await
            .expect_err("an explicit @LATEST is past the bound ceiling");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::SnapshotBoundExceeded { .. })
        ));
    }

    /// AC3/AC6: pin band N cannot see a node minted at band N+1.
    #[tokio::test]
    async fn hylla_node_full_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let n1 = node_at(
            &artifact,
            "one.rs",
            "code.Function",
            "One",
            Snapshot::committed(1).unwrap(),
        );
        let n2 = node_at(
            &artifact,
            "two.rs",
            "code.Function",
            "Two",
            Snapshot::committed(2).unwrap(),
        );
        let n2_id = n2.core.id.clone();
        let server = server_with_bands(vec![n1, n2], ScopeBinding::unrestricted()).await;

        // The band-2 node is invisible at a band-1 pin.
        let err = server
            .run_node_full(params_at(&n2_id.to_string(), &artifact, "snapshot:1000000"))
            .await
            .expect_err("band-2 node must not resolve at a band-1 pin");
        assert!(matches!(
            err,
            ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
        ));

        // ... but visible at HEAD.
        let ok = server
            .run_node_full(params_at(&n2_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("band-2 node resolves at HEAD");
        assert_eq!(ok.id, n2_id.to_string());
    }

    /// AC6: a main-bound `node_full` cannot resolve a dev-branch node id.
    #[tokio::test]
    async fn hylla_node_full_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-read-fixture", "dev").unwrap();
        let on_dev = node(&dev, "d.rs", "code.Function", "DevOnly");
        let on_main = node(&main, "m.rs", "code.Function", "MainOnly");
        let dev_id = on_dev.core.id.clone();
        let server = server_with_bands(vec![on_main, on_dev], ScopeBinding::unrestricted()).await;

        let err = server
            .run_node_full(params_at(&dev_id.to_string(), &main, "@LATEST"))
            .await
            .expect_err("a main-bound lookup must not resolve a dev node");
        assert!(matches!(
            err,
            ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
        ));
    }

    /// AC6: `node_full` at a committed pin returns the committed row, never the
    /// in-flight working edit's content.
    #[tokio::test]
    async fn hylla_node_full_working_row_never_surfaces() {
        let artifact = artifact();
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let scope = Scope::Artifact(artifact.clone());
        let mut seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        seed.core.name = "committedname".into();
        let seed_id = seed.core.id.clone();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![seed],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");
        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workingname".into();
        storage
            .advance_working(WorkingAdvance {
                node: wip,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
            })
            .await
            .expect("advance working");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_node_full(params_at(&seed_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("node_full");
        assert_eq!(
            out.name, "committedname",
            "a committed-pinned read never surfaces the working-band edit's content"
        );
    }

    /// AC5: a bound server refuses a branch outside its pin with the typed
    /// refusal — binding-match path exercised end-to-end.
    #[tokio::test]
    async fn hylla_node_full_bound_server_refuses_branch_mismatch() {
        let artifact = artifact();
        let target = node(&artifact, "t.rs", "code.Function", "T");
        let target_id = target.core.id.clone();
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let scope = ScopeBinding::unrestricted().with_authority(Some(binding));
        let server = server_with(target, scope).await;

        let err = server
            .run_node_full(NodeFullParams {
                branch: "dev".into(),
                ..params_at(&target_id.to_string(), &artifact, "@LATEST")
            })
            .await
            .expect_err("a bound server must refuse another branch");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::BranchMismatch { .. })
        ));
    }
}
