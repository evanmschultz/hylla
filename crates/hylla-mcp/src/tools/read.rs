//! `hylla_node_full` — full detail for a single node, scope-filtered per
//! SPEC §1.1.16.
//!
//! A direct `get_node` lookup bypasses `hylla-search`'s ranking entirely (a
//! caller already has an exact id, from a prior search/nav hit) — this is a
//! thin wrapper over [`hylla_storage::Storage::get_node`] plus the
//! visibility gate every read tool in this crate applies.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{ToolError, artifact_scope, visible};
use crate::HyllaServer;

/// Wire params for `hylla_node_full`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct NodeFullParams {
    /// The exact node id to look up (as returned by `hylla_search`/
    /// `hylla_graph_nav`).
    pub id: String,
    /// Restrict the lookup to one artifact — must be given together with
    /// `branch`; when either is absent, the lookup targets corpus scope
    /// (the only other scope a node id can live in, per
    /// [`hylla_model::Scope`]).
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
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
    /// The node's id.
    pub id: String,
    /// Structural kind (e.g. `code.Function`).
    pub kind: String,
    /// Human-readable display name.
    pub name: String,
    /// Byte-range locator, if the node is byte-addressable (`None` for
    /// non-byte-addressable content like PDF/EPUB pages).
    pub locator: Option<LocatorDto>,
    /// Raw extracted text (Layer2 page text for `doc.Page` nodes); `None`
    /// for `code.*`/`doc.Section` nodes, whose text is reconstructible from
    /// the source file at `locator`'s range instead.
    pub content: Option<String>,
    /// The version this row became current at.
    pub version_start: i64,
    /// The version this row stopped being current at, or `None` if it is
    /// still HEAD.
    pub version_end: Option<i64>,
    /// `enrichment_status` if this node has been enriched or marked
    /// ineligible, `None` if it hasn't reached the enrichment pipeline yet.
    pub enrichment_status: Option<String>,
    /// This node's grounded summary prose, once `enrichment_status` is
    /// `enriched`.
    pub summary: Option<String>,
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
    async fn run_node_full(&self, params: NodeFullParams) -> Result<NodeFullOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?
            .unwrap_or(hylla_model::Scope::Corpus);
        let id = super::search::parse_node_id(params.id.clone());

        let node = self.storage().get_node(&scope, &id).await?;

        // Non-byte-addressable nodes carry no locator and thus no language
        // either (see `NodeCore`'s own doc) — the visibility check mirrors
        // `search`'s, just with `language: None` since `NodeCore` has no
        // language field at all.
        if !visible(self.scope(), node.core.kind.as_str(), None) {
            return Err(ToolError::NodeNotVisible { id: params.id });
        }

        Ok(NodeFullOutput {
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
            version_start: node.version.version_start.value(),
            version_end: node.version.version_end.map(|v| v.value()),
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
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-read-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    async fn server_with(target: Node, scope: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact_scope = target.core.scope.clone();
        storage
            .apply(ChangeSet {
                scope: artifact_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![target],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        HyllaServer::new(scope, Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_node_full_returns_the_node_by_exact_id() {
        let artifact = artifact();
        let target = node(&artifact, "target.rs", "code.Function", "DoThing");
        let target_id = target.core.id.clone();
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let out = server
            .run_node_full(NodeFullParams {
                id: target_id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
            .await
            .expect("node_full");

        assert_eq!(out.id, target_id.to_string());
        assert_eq!(out.kind, "code.Function");
        assert_eq!(out.name, "DoThing");
        assert_eq!(out.version_start, 1);
        assert_eq!(out.version_end, None);
    }

    #[tokio::test]
    async fn hylla_node_full_surfaces_a_pages_stored_content_text() {
        let artifact = artifact();
        let mut target = node(&artifact, "doc.pdf/0", "doc.Page", "page-0");
        target.core.content = Some("the extracted page body text".to_string());
        let target_id = target.core.id.clone();
        let server = server_with(target, ScopeBinding::unrestricted()).await;

        let out = server
            .run_node_full(NodeFullParams {
                id: target_id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
            .await
            .expect("node_full");

        assert_eq!(out.content.as_deref(), Some("the extracted page body text"));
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
            .run_node_full(NodeFullParams {
                id: target_id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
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
            .run_node_full(NodeFullParams {
                id: target_id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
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
            .run_node_full(NodeFullParams {
                id: missing_id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
            .await
            .expect_err("a missing id must fail, never a zero-value node");
        assert!(matches!(
            err,
            ToolError::Storage(hylla_storage::StorageError::NodeNotFound { .. })
        ));
    }
}
