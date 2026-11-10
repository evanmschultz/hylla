//! `hylla_node_full`, `hylla_node_history` and `hylla_snapshot_list` — exact node
//! detail and complete persisted node/snapshot histories.
//!
//! Point reads enforce the authority ceiling. Complete histories refuse bound
//! authority because one point pin cannot authorize every version.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{ToolError, visible};
use crate::HyllaServer;

/// Wire params for `hylla_node_full`.
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeFullParams {
    /// The exact node id to look up (as returned by `hylla_search`/
    /// `hylla_graph_nav`).
    pub id: String,
    /// The bound artifact this lookup reads — MANDATORY authority (SPEC
    /// §3.1.3); the read is artifact/branch/snapshot-pinned before storage.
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
}

/// Exact scoped identity whose complete committed history is requested.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeHistoryParams {
    /// Exact path id, not a prefix.
    pub id: String,
    /// Artifact identity.
    pub artifact_id: String,
    /// Branch identity.
    pub branch: String,
}

/// Exhausted committed history, oldest version first.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NodeHistoryOutput {
    /// Each persisted row's own identity, window and payload.
    pub versions: Vec<NodeFullOutput>,
    /// False because this read has no implicit cap.
    pub truncated: bool,
}

/// Identity of the artifact history to list. A point pin cannot describe history.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnapshotListParams {
    /// Artifact whose persisted mappings are requested.
    pub artifact_id: String,
    /// Branch is part of the artifact identity, never a wildcard.
    pub branch: String,
}

/// One persisted mapping, including mappings that no graph window dates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapshotListRow {
    /// Packed snapshot identity, distinct from a release version.
    pub snapshot: i64,
    /// Encoding of this row's release value, absent when it has no release.
    pub scheme: Option<String>,
    /// Opaque release value in this row's scheme.
    pub version: Option<i64>,
    /// Optional display label, kept independently of the release value.
    pub label: Option<String>,
    /// Optional source commit provenance.
    pub git_hash: Option<String>,
    /// Persisted snapshot time, absent for an undated mapping.
    pub created_at: Option<String>,
    /// Whether the time was backfilled; absent when no time exists.
    pub backfilled: Option<bool>,
}

/// Complete mapping membership: no implicit first page or point-in-time cut.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SnapshotListOutput {
    /// Every persisted mapping in ascending snapshot order.
    pub snapshots: Vec<SnapshotListRow>,
    /// False because this surface drains every mapping.
    pub truncated: bool,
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
    /// Persisted UUID of this selected version range.
    pub uuid: String,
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
    /// `true` when a structural-only ingest wrote this node: its content has
    /// NO embedding, so vector search cannot find it by meaning, and ingest
    /// wrote no summary for it.
    pub structural_only: bool,
}

#[tool_router(router = read_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Complete node history cannot honor a bound point authority.
    #[tool(
        name = "hylla_node_history",
        description = "Complete committed history for one exact scoped node id, oldest first. Each row includes its persisted UUID, window and full historical payload. No implicit cap. Refuses bound serve authority because complete history cannot honor a point pin."
    )]
    async fn hylla_node_history_tool(
        &self,
        Parameters(params): Parameters<NodeHistoryParams>,
    ) -> Result<Json<NodeHistoryOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_node_history")?;
        self.run_node_history(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Complete history is explicit, not an as-of projection.
    #[tool(
        name = "hylla_snapshot_list",
        description = "Lists every persisted snapshot mapping for one artifact and branch, with each row's optional release scheme, version, label, git hash and snapshot time. Mapping-only rows remain visible without a time. Refuses a bound serve because complete history cannot honour a single snapshot pin. No implicit limit."
    )]
    async fn hylla_snapshot_list_tool(
        &self,
        Parameters(params): Parameters<SnapshotListParams>,
    ) -> Result<Json<SnapshotListOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_snapshot_list")?;
        self.run_snapshot_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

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
    pub(crate) async fn run_node_history(
        &self,
        params: NodeHistoryParams,
    ) -> Result<NodeHistoryOutput, ToolError> {
        if self.scope().authority.is_some() {
            return Err(crate::McpError::HistoryRequiresUnbound {
                wire_name: "hylla_node_history".into(),
            }
            .into());
        }
        let artifact =
            hylla_model::ArtifactRef::new(params.artifact_id, params.branch).map_err(|err| {
                crate::McpError::AuthorityMissing {
                    detail: err.to_string(),
                }
            })?;
        let scope = hylla_model::Scope::Artifact(artifact);
        let id = super::search::parse_node_id(params.id.clone());
        let rows = self
            .storage()
            .persisted_node_rows(&scope, &id, None)
            .await?;
        let mut versions = Vec::with_capacity(rows.len());
        for row in rows {
            if !visible(self.scope(), row.node.core.kind.as_str(), None) {
                return Err(ToolError::NodeNotVisible { id: params.id });
            }
            versions.push(node_output(row));
        }
        Ok(NodeHistoryOutput {
            versions,
            truncated: false,
        })
    }

    pub(crate) async fn run_snapshot_list(
        &self,
        params: SnapshotListParams,
    ) -> Result<SnapshotListOutput, ToolError> {
        // History must not turn a bound point read into an artifact-wide read,
        // even when its bind-time pin was @LATEST.
        if self.scope().authority.is_some() {
            return Err(crate::McpError::HistoryRequiresUnbound {
                wire_name: "hylla_snapshot_list".into(),
            }
            .into());
        }
        let artifact =
            hylla_model::ArtifactRef::new(params.artifact_id, params.branch).map_err(|err| {
                crate::McpError::AuthorityMissing {
                    detail: err.to_string(),
                }
            })?;
        let scope = hylla_model::Scope::Artifact(artifact.clone());
        let mappings = self.storage().snapshot_versions(&artifact).await?;
        let mut snapshots = Vec::with_capacity(mappings.len());
        for mapping in mappings {
            // The port exposes point times, not a bulk time read. An absent
            // time is not an absent mapping: mapping membership is authoritative.
            let time = self
                .storage()
                .snapshot_time(&scope, mapping.snapshot)
                .await?;
            snapshots.push(SnapshotListRow {
                snapshot: mapping.snapshot.value(),
                scheme: mapping
                    .version
                    .as_ref()
                    .map(|stamp| stamp.scheme.as_str().into()),
                version: mapping.version.as_ref().map(|stamp| stamp.value),
                label: mapping.label,
                git_hash: mapping.git_hash,
                created_at: time.as_ref().map(|time| time.created_at.clone()),
                backfilled: time.map(|time| time.backfilled),
            });
        }
        Ok(SnapshotListOutput {
            snapshots,
            truncated: false,
        })
    }

    /// Cross-module tests need the authority gate, persisted UUID and selected
    /// payload together; a raw node stream bypasses that production boundary.
    pub(crate) async fn run_node_full(
        &self,
        params: NodeFullParams,
    ) -> Result<NodeFullOutput, ToolError> {
        // Authority mandatory: the node + its window are read AS OF the resolved
        // pin (`bounded.at`) within the bound artifact scope — a HEAD `get_node`
        // would ignore the pin and leak a later-band or working-band row.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let id = super::search::parse_node_id(params.id.clone());

        let row = self
            .storage()
            .persisted_node_rows(&scope, &id, Some(bounded.at))
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| hylla_storage::StorageError::NodeNotFound {
                scope: scope.clone(),
                id: id.clone(),
            })?;
        let node = &row.node;

        // Non-byte-addressable nodes carry no locator and thus no language
        // either (see `NodeCore`'s own doc) — the visibility check mirrors
        // `search`'s, just with `language: None` since `NodeCore` has no
        // language field at all.
        if !visible(self.scope(), node.core.kind.as_str(), None) {
            return Err(ToolError::NodeNotVisible { id: params.id });
        }

        Ok(node_output(row))
    }
}

fn node_output(row: hylla_storage::PersistedNode) -> NodeFullOutput {
    let node = row.node;
    NodeFullOutput {
        uuid: row.uuid,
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

    /// xxHash64-shaped `region_hash` a first-edit working advance anchors on.
    const REGION_HEX: &str = "ef46db3751d8e999";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-read-fixture", "main").unwrap()
    }

    /// Full-authority `node_full` params pinned to `pin`.
    fn params_at(id: &str, artifact: &ArtifactRef, pin: &str) -> NodeFullParams {
        NodeFullParams {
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

    async fn assert_snapshot_list_handler_refuses_bound_history(pin: VersionPin) {
        let artifact = artifact();
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        storage.ensure_schema().await.expect("schema");
        let first = Snapshot::committed(1).unwrap();
        let second = Snapshot::committed(2).unwrap();
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![node(&artifact, "control.rs", "code.Function", "Control")],
                edges: Vec::new(),
            })
            .await
            .expect("committed HEAD for the latest binding");
        for snapshot in [first, second] {
            storage
                .record_snapshot_version(
                    &artifact,
                    &hylla_storage::SnapshotVersion {
                        snapshot,
                        version: Some(hylla_model::ReleaseStamp::git_ordinal(snapshot.value())),
                        label: Some(format!("handler-control-{}", snapshot.value())),
                        git_hash: Some(format!("{:040x}", snapshot.value())),
                    },
                )
                .await
                .expect("seed real persisted mapping");
        }
        let params = || SnapshotListParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
        };
        let unbound = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let listed = unbound
            .run_snapshot_list(params())
            .await
            .expect("unbound handler control");
        assert_eq!(
            listed
                .snapshots
                .iter()
                .map(|row| row.snapshot)
                .collect::<Vec<_>>(),
            vec![first.value(), second.value()]
        );
        assert!(!listed.truncated);

        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: pin,
            version_range: None,
            identity: None,
        };
        let bound = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            storage,
        );
        let err = bound
            .run_snapshot_list(params())
            .await
            .expect_err("bound handler refuses history");
        assert!(
            matches!(
                &err,
                ToolError::Scope(crate::McpError::HistoryRequiresUnbound { wire_name })
                    if wire_name == "hylla_snapshot_list"
            ),
            "exact handler refusal, not a dispatcher or storage error: {err:?}"
        );
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(
            wire.data.as_ref().and_then(|data| data.get("hylla_error")),
            Some(&serde_json::json!("history-requires-unbound"))
        );
    }

    #[tokio::test]
    async fn snapshot_list_handler_refuses_a_bound_snapshot() {
        assert_snapshot_list_handler_refuses_bound_history(VersionPin::Snapshot(
            Snapshot::committed(1).unwrap(),
        ))
        .await;
    }

    #[tokio::test]
    async fn snapshot_list_handler_refuses_a_bind_time_latest_pin() {
        assert_snapshot_list_handler_refuses_bound_history(VersionPin::Latest).await;
    }

    #[tokio::test]
    async fn node_history_handler_refuses_bound_authority_and_preserves_unbound_payloads() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        storage.ensure_schema().await.expect("schema");
        let mut id = None;
        for ordinal in 1..=3 {
            let mut target = node_at(
                &artifact,
                "history",
                "code.Function",
                "History",
                Snapshot::committed(ordinal).unwrap(),
            );
            target.core.content = Some(format!("historical payload {ordinal}"));
            id = Some(target.core.id.clone());
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![target],
                    edges: Vec::new(),
                })
                .await
                .expect("apply");
        }
        let id = id.unwrap();
        let params = || NodeHistoryParams {
            id: id.to_string(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
        };
        let expected = storage
            .node_windows(&scope, &id)
            .await
            .expect("persisted UUIDs");
        let unbound = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let output = unbound
            .run_node_history(params())
            .await
            .expect("unbound control");
        assert!(!output.truncated);
        assert_eq!(output.versions.len(), 3);
        for (index, row) in output.versions.iter().enumerate() {
            assert_eq!(row.uuid, expected[index].uuid);
            assert_eq!(
                row.content,
                Some(format!("historical payload {}", index + 1))
            );
            assert_eq!(row.version_start, expected[index].start.snapshot.value());
            assert_eq!(
                row.version_end,
                expected[index].end.as_ref().map(|end| end.snapshot.value())
            );
        }
        for pin in [
            VersionPin::Latest,
            VersionPin::Snapshot(Snapshot::committed(2).unwrap()),
        ] {
            let binding = AuthorityBinding {
                artifact: artifact.clone(),
                version_pin: pin,
                version_range: None,
                identity: None,
            };
            let bound = HyllaServer::new(
                ScopeBinding::unrestricted().with_authority(Some(binding)),
                storage.clone(),
            );
            let error = bound
                .run_node_history(params())
                .await
                .expect_err("handler refuses");
            assert!(matches!(error,
                ToolError::Scope(crate::McpError::HistoryRequiresUnbound { ref wire_name })
                    if wire_name == "hylla_node_history"));
            let wire: rmcp::ErrorData = error.into();
            assert_eq!(
                wire.data.as_ref().and_then(|data| data.get("hylla_error")),
                Some(&serde_json::json!("history-requires-unbound"))
            );
        }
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
        assert_eq!(out.version_start, Snapshot::committed(1).unwrap().value());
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
            .run_node_full(params_at(&target_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("node_full");

        assert_eq!(out.content.as_deref(), Some("the extracted page body text"));
    }

    /// A node a structural-only ingest wrote says so on the read (DL-320 item
    /// 4); one an embedding ingest wrote says it is not.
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

    /// DL-257: a request with no pin reads the latest — the open windows. A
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
        assert_eq!(latest.version_end, None, "only an open window answers");

        let explicit = server
            .run_node_full(params_at(&id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("explicit @LATEST");
        assert_eq!(explicit.name, latest.name);
        assert_eq!(explicit.version_start, latest.version_start);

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
