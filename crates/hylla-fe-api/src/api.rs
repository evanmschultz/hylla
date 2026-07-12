//! The `FeApi` port: the trait the axum devserver (this crate's
//! `bin/devserver.rs`) and (later) the Tauri command shim both expose over
//! [`hylla_storage::Storage`].
//!
//! Per `docs/MVP_BUILD_PLAN.md` U7.1's acceptance line, this crate's `FeApi`
//! surface is exactly: artifacts list, `graph_view` (decl-level granularity,
//! folding info, and concept communities), `search`, node detail,
//! `graph_stats`, ingest start/progress, enrichment coverage. The fuller
//! seventeen-method sketch in `docs/RUST_REWRITE_EVALUATION.md` is a
//! later-wave superset, not this unit's scope.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use camino::Utf8Path;
use futures::StreamExt;
use hylla_ingest::builder::code::CodeBuilder;
use hylla_ingest::builder::registry::NodeLookup;
use hylla_ingest::parser::FileParser;
use hylla_ingest::router::Route;
use hylla_ingest::walker;
use hylla_model::{
    ArtifactRef, ChangeSet, EdgeFamily, EdgeQuery, Node, NodeId, NodeQuery, Page, Scope, SearchHit,
    SearchQuery, Version,
};
use hylla_search::analytics::GraphStats;
use hylla_storage::{ArtifactMeta, Storage, StorageError};

use crate::dto::{
    ArtifactSummary, EnrichmentCoverage, FeError, GraphNode, GraphView, GraphViewQuery,
    IngestRequest, IngestRunId, IngestStatus, IngestSummary, NodeDetail, passes_decl_level_filter,
};

/// The FE-facing capability surface: everything the axum devserver /
/// (later) Tauri shim exposes to the frontend.
///
/// `#[async_trait]` for the same object-safety reason
/// [`hylla_storage::Storage`] uses it — every real consumer holds this
/// behind `Arc<dyn FeApi>`, not a generic parameter.
#[async_trait]
pub trait FeApi: Send + Sync {
    /// Every artifact storage tracks, with its bookkeeping metadata.
    async fn list_artifacts(&self) -> Result<Vec<ArtifactSummary>, FeError>;

    /// A filtered, decl-level-by-default view of one scope's graph, with
    /// folding info and (optionally) concept communities.
    async fn graph_view(&self, q: GraphViewQuery) -> Result<GraphView, FeError>;

    /// Runs `q` through `hylla_search::keyword::search` (imports facet +
    /// qualified-identifier ranking) against the storage-backed search
    /// capability.
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, FeError>;

    /// One node's full detail: itself plus every incoming/outgoing edge.
    async fn node_detail(&self, scope: Scope, id: NodeId) -> Result<NodeDetail, FeError>;

    /// Whole-scope (or whole-store, if `scope` is `None`) graph counts.
    async fn graph_stats(&self, scope: Option<Scope>) -> Result<GraphStats, FeError>;

    /// Starts a code-only ingest run in the background, returning a handle
    /// to poll/stream via [`FeApi::ingest_status`].
    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestRunId, FeError>;

    /// The current state of a run started via [`FeApi::ingest_start`].
    ///
    /// # Errors
    /// [`FeError::IngestRunNotFound`] if `id` was never issued by this
    /// process (there is no persistence across restarts — a run handle is
    /// process-lifetime, matching the devserver's own in-memory scope).
    async fn ingest_status(&self, id: &IngestRunId) -> Result<IngestStatus, FeError>;

    /// Bottom-up-summary coverage for one artifact's scope.
    async fn enrichment_coverage(
        &self,
        artifact: ArtifactRef,
    ) -> Result<EnrichmentCoverage, FeError>;
}

/// Maps a [`FeError`] to an HTTP response for the axum devserver:
/// `NotFound`-shaped variants become `404`, a bad FE-supplied identity
/// becomes `400`, everything else `500`. The body is always
/// `{"error": "<message>"}` so a Playwright assertion never has to parse a
/// bare string.
///
/// Defined here (in the lib crate that owns [`FeError`]) rather than in
/// `bin/devserver.rs`: `bin/devserver.rs` compiles as its own crate, and
/// Rust's orphan rule forbids implementing a foreign trait (`axum`'s
/// `IntoResponse`) for a foreign type (`FeError`, defined in this crate but
/// foreign from the bin crate's point of view) there.
impl IntoResponse for FeError {
    fn into_response(self) -> Response {
        let status = match &self {
            FeError::Storage(StorageError::ArtifactNotFound(_))
            | FeError::Storage(StorageError::NodeNotFound { .. })
            | FeError::IngestRunNotFound(_) => StatusCode::NOT_FOUND,
            FeError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(serde_json::json!({ "error": self.to_string() })),
        )
            .into_response()
    }
}

/// Adapts a [`Storage`] to [`NodeLookup`] for [`CodeBuilder`], turning
/// [`StorageError::NodeNotFound`] into `Ok(None)` — the same bridge
/// `hylla_ingest::pipeline`'s (private) `StorageNodeLookup` performs, but
/// this crate cannot reuse it directly (it is not exported) and does not
/// use `IngestPipeline` itself (see [`run_code_ingest`]'s doc), so this is
/// the same three-line adapter re-expressed here rather than duplicating
/// `IngestPipeline`'s orchestration.
struct StorageNodeLookup<'s>(&'s dyn Storage);

#[async_trait]
impl NodeLookup for StorageNodeLookup<'_> {
    type Error = StorageError;

    async fn lookup(&self, scope: &Scope, id: &NodeId) -> Result<Option<Node>, StorageError> {
        match self.0.get_node(scope, id).await {
            Ok(node) => Ok(Some(node)),
            Err(StorageError::NodeNotFound { .. }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

/// Walks `repo`, parses+builds every byte-addressable (`Route::Bage`) file
/// via `hylla_ingest`'s own [`FileParser`]/[`CodeBuilder`], and lands the
/// batch through `storage.apply` — enforcing the same forward-only re-ingest
/// guard `hylla_ingest::IngestPipeline::ingest` does.
///
/// This is NOT `IngestPipeline::ingest`: that entry point is generic over a
/// `hylla_doc::DocLoader` and a `hylla_storage::BlobStore`-backed blob
/// store, and this crate depends on neither `hylla-doc` nor `hylla-blob-fs`
/// (out of `docs/MVP_BUILD_PLAN.md` U7.1's scope — the FE's code-only
/// ingest surface never needs to bind the native pdfium library). Files
/// routed to [`Route::Doc`] (PDF/EPUB) are reported as skipped rather than
/// failing the whole run, mirroring `hylla_ingest::runner::run_file`'s own
/// `SkipReason::NoDocLoaderConfigured` behavior for an unconfigured
/// `doc_loader`. A per-file parse failure is likewise counted as skipped
/// (not fatal to the run) — the acceptance-critical property is that ingest
/// is never silently short: `files_skipped` always reports the count.
async fn run_code_ingest(
    storage: &dyn Storage,
    repo: &Utf8Path,
    artifact: ArtifactRef,
    version: Version,
) -> Result<IngestSummary, FeError> {
    match storage.get_artifact(&artifact).await {
        Ok(meta) if !version.is_forward_from(meta.latest_version) => {
            return Err(FeError::Storage(StorageError::Backend(Box::new(
                std::io::Error::other(format!(
                    "re-ingest rejected: version {} is not forward of current {} (forward-only ingest)",
                    version.value(),
                    meta.latest_version.value()
                )),
            ))));
        }
        Ok(_) => {}
        Err(StorageError::ArtifactNotFound(_)) => {}
        Err(other) => return Err(other.into()),
    }

    let walked = walker::walk(repo).map_err(|source| {
        FeError::Storage(StorageError::Backend(Box::new(std::io::Error::other(
            source.to_string(),
        ))))
    })?;

    let parser = FileParser::new();
    let reader = StorageNodeLookup(storage);
    let builder = CodeBuilder::new(&reader);
    let scope = Scope::Artifact(artifact.clone());

    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut evict_file_paths = Vec::new();
    let mut files_ingested = 0u64;
    let mut files_skipped = 0u64;

    for file in &walked {
        if !matches!(file.route, Route::Bage(_)) {
            files_skipped += 1;
            continue;
        }
        let parsed = match parser.parse_file(&file.path) {
            Ok(p) => p,
            Err(_) => {
                files_skipped += 1;
                continue;
            }
        };
        let out = builder
            .build_file(&artifact, version, &parsed)
            .await
            .map_err(|source| {
                FeError::Storage(StorageError::Backend(Box::new(std::io::Error::other(
                    source.to_string(),
                ))))
            })?;
        nodes.extend(out.nodes);
        edges.extend(out.edges);
        evict_file_paths.push(file.path.clone());
        files_ingested += 1;
    }

    let cs = ChangeSet {
        scope,
        evict_file_paths,
        nodes,
        edges,
    };
    let report = storage.apply(cs).await?;

    storage
        .upsert_artifact(
            &artifact,
            &ArtifactMeta {
                display_name: artifact.artifact_id.to_string(),
                latest_version: version,
            },
        )
        .await?;

    Ok(IngestSummary {
        files_walked: walked.len() as u64,
        files_ingested,
        files_skipped,
        nodes_written: report.nodes_written,
        edges_written: report.edges_written,
        windows_closed: report.windows_closed,
    })
}

/// The real [`FeApi`] implementation, backed by one shared [`Storage`]
/// adapter.
///
/// Holds `Arc<dyn Storage>` (not a generic `S: Storage`) so this type
/// itself stays object-safety-free to construct while still being usable
/// behind `Arc<dyn FeApi>` — the shape both the axum devserver and the
/// (future) Tauri command shim hold.
pub struct LiveFeApi {
    storage: Arc<dyn Storage>,
    ingest_runs: Mutex<HashMap<IngestRunId, IngestStatus>>,
    next_run_id: AtomicU64,
}

impl LiveFeApi {
    /// Builds a `LiveFeApi` over `storage`. Callers are responsible for
    /// having already called `storage.ensure_schema()`.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            ingest_runs: Mutex::new(HashMap::new()),
            next_run_id: AtomicU64::new(1),
        }
    }

    /// Runs [`run_code_ingest`] synchronously against this instance's
    /// storage and returns the resulting [`IngestSummary`]/error — the
    /// blocking-call half of `ingest_start`'s spawn-and-poll shape, split
    /// out so tests can call it directly without a background task.
    async fn ingest_now(&self, req: &IngestRequest) -> Result<IngestSummary, FeError> {
        run_code_ingest(
            self.storage.as_ref(),
            &req.repo,
            req.artifact.clone(),
            Version::new(req.version),
        )
        .await
    }
}

#[async_trait]
impl FeApi for LiveFeApi {
    async fn list_artifacts(&self) -> Result<Vec<ArtifactSummary>, FeError> {
        let rows = self.storage.list_artifacts().await?;
        Ok(rows
            .into_iter()
            .map(|(artifact, meta)| ArtifactSummary { artifact, meta })
            .collect())
    }

    async fn graph_view(&self, q: GraphViewQuery) -> Result<GraphView, FeError> {
        let mut node_stream = self.storage.nodes(NodeQuery {
            scope: Some(q.scope.clone()),
            ..Default::default()
        });
        let mut nodes = Vec::new();
        while let Some(node) = node_stream.next().await {
            let node = node?;
            if passes_decl_level_filter(node.core.kind.as_str(), &q.kinds) {
                nodes.push(node);
            }
        }

        let mut edge_stream = self.storage.edges(EdgeQuery {
            scope: Some(q.scope.clone()),
            ..Default::default()
        });
        let mut edges = Vec::new();
        while let Some(edge) = edge_stream.next().await {
            edges.push(edge?);
        }

        let has_children_from: std::collections::HashSet<&NodeId> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains)
            .map(|e| &e.from)
            .collect();

        let node_total = nodes.len() as u64;
        let edge_total = edges.len() as u64;
        let graph_nodes = nodes
            .into_iter()
            .map(|node| {
                let has_children = has_children_from.contains(&node.core.id);
                GraphNode { node, has_children }
            })
            .collect();

        let communities = if q.include_communities {
            hylla_search::analytics::get_community(self.storage.as_ref()).await?
        } else {
            Vec::new()
        };

        Ok(GraphView {
            nodes: graph_nodes,
            edges,
            node_total,
            edge_total,
            truncated: false,
            communities,
        })
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, FeError> {
        Ok(hylla_search::search(self.storage.as_ref(), q).await?)
    }

    async fn node_detail(&self, scope: Scope, id: NodeId) -> Result<NodeDetail, FeError> {
        let node = self.storage.get_node(&scope, &id).await?;

        let mut incoming = Vec::new();
        let mut incoming_stream = self.storage.edges(EdgeQuery {
            scope: Some(scope.clone()),
            to: Some(id.clone()),
            ..Default::default()
        });
        while let Some(edge) = incoming_stream.next().await {
            incoming.push(edge?);
        }

        let mut outgoing = Vec::new();
        let mut outgoing_stream = self.storage.edges(EdgeQuery {
            scope: Some(scope),
            from: Some(id),
            ..Default::default()
        });
        while let Some(edge) = outgoing_stream.next().await {
            outgoing.push(edge?);
        }

        Ok(NodeDetail {
            node,
            incoming,
            outgoing,
        })
    }

    async fn graph_stats(&self, scope: Option<Scope>) -> Result<GraphStats, FeError> {
        Ok(hylla_search::analytics::graph_stats(self.storage.as_ref(), scope).await?)
    }

    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestRunId, FeError> {
        let seq = self.next_run_id.fetch_add(1, Ordering::SeqCst);
        let run_id = IngestRunId(format!("ingest-{seq}"));
        {
            let mut runs = self
                .ingest_runs
                .lock()
                .expect("ingest_runs mutex is never held across an await point");
            runs.insert(run_id.clone(), IngestStatus::Running);
        }

        let outcome = self.ingest_now(&req).await;

        let status = match outcome {
            Ok(summary) => IngestStatus::Completed(summary),
            Err(err) => IngestStatus::Failed(err.to_string()),
        };
        {
            let mut runs = self
                .ingest_runs
                .lock()
                .expect("ingest_runs mutex is never held across an await point");
            runs.insert(run_id.clone(), status);
        }

        Ok(run_id)
    }

    async fn ingest_status(&self, id: &IngestRunId) -> Result<IngestStatus, FeError> {
        let runs = self
            .ingest_runs
            .lock()
            .expect("ingest_runs mutex is never held across an await point");
        runs.get(id)
            .cloned()
            .ok_or_else(|| FeError::IngestRunNotFound(id.0.clone()))
    }

    async fn enrichment_coverage(
        &self,
        artifact: ArtifactRef,
    ) -> Result<EnrichmentCoverage, FeError> {
        let scope = Scope::Artifact(artifact);
        let mut node_stream = self.storage.nodes(NodeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        let mut total = 0u64;
        let mut summarized = 0u64;
        while let Some(node) = node_stream.next().await {
            let node = node?;
            total += 1;
            if node.enrichment.is_some() {
                summarized += 1;
            }
        }
        let coverage_ratio = if total == 0 {
            0.0
        } else {
            summarized as f32 / total as f32
        };
        Ok(EnrichmentCoverage {
            total_nodes: total,
            summarized_nodes: summarized,
            coverage_ratio,
        })
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::{ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, VersionWindow};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    async fn store() -> Arc<dyn Storage> {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // Fully-qualified: `Storage::ensure_schema` chains the FTS5/vector
        // DDL on top of the inherent `LibsqlStorage::ensure_schema`'s base
        // tables (see `hylla-storage-libsql/src/lib.rs`'s trait-impl doc) —
        // calling `storage.ensure_schema()` here would silently resolve to
        // the inherent method by name resolution and leave search unusable.
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        Arc::new(storage)
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/fe-api-fixture", "main").unwrap()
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
            version: VersionWindow::open(Version::new(1)),
            enrichment: None,
        }
    }

    #[tokio::test]
    async fn list_artifacts_reports_every_tracked_artifact() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Version::new(1),
                },
            )
            .await
            .expect("upsert_artifact");

        let rows = api.list_artifacts().await.expect("list_artifacts");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, artifact);
        assert_eq!(rows[0].meta.display_name, "fixture");
    }

    #[tokio::test]
    async fn graph_view_excludes_bookkeeping_kinds_by_default_and_reports_true_totals() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let visible = node(&artifact, "a.rs", "code.Function", "a");
        let bookkeeping = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![visible.clone(), bookkeeping],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_communities: false,
            })
            .await
            .expect("graph_view");

        assert_eq!(view.node_total, 1, "bookkeeping kind excluded by default");
        assert_eq!(view.nodes.len(), 1);
        assert_eq!(view.nodes[0].node.core.id, visible.core.id);
        assert!(!view.truncated, "graph_view never silently truncates");
    }

    #[tokio::test]
    async fn graph_view_marks_a_node_with_a_contains_edge_as_having_children() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let parent = node(&artifact, "file.rs", "code.File", "file.rs");
        let child = node(&artifact, "file.rs#fn", "code.function_item", "fn");
        let contains = hylla_model::Edge {
            from: parent.core.id.clone(),
            to: child.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![contains],
            })
            .await
            .expect("apply");

        let view = api
            .graph_view(GraphViewQuery {
                scope,
                kinds: Vec::new(),
                include_communities: false,
            })
            .await
            .expect("graph_view");

        let parent_view = view
            .nodes
            .iter()
            .find(|n| n.node.core.id == parent.core.id)
            .expect("parent present");
        assert!(parent_view.has_children);
        let child_view = view
            .nodes
            .iter()
            .find(|n| n.node.core.id == child.core.id)
            .expect("child present");
        assert!(!child_view.has_children);
    }

    #[tokio::test]
    async fn search_finds_a_node_by_exact_name() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let target = node(&artifact, "probe.rs", "code.Function", "feapisearchprobe");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let page = api
            .search(SearchQuery {
                query: "feapisearchprobe".to_string(),
                scope: Some(scope),
                ..Default::default()
            })
            .await
            .expect("search");
        assert!(page.items.iter().any(|hit| hit.id == target.core.id));
    }

    #[tokio::test]
    async fn node_detail_reports_incoming_and_outgoing_edges() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let calls = hylla_model::Edge {
            from: a.core.id.clone(),
            to: b.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            version: VersionWindow::open(Version::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![calls],
            })
            .await
            .expect("apply");

        let detail = api
            .node_detail(scope.clone(), b.core.id.clone())
            .await
            .expect("node_detail");
        assert_eq!(detail.node.core.id, b.core.id);
        assert_eq!(detail.incoming.len(), 1);
        assert_eq!(detail.outgoing.len(), 0);

        let detail_a = api
            .node_detail(scope, a.core.id.clone())
            .await
            .expect("node_detail");
        assert_eq!(detail_a.outgoing.len(), 1);
        assert_eq!(detail_a.incoming.len(), 0);
    }

    #[tokio::test]
    async fn graph_stats_matches_hylla_search_analytics() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let stats = api.graph_stats(Some(scope)).await.expect("graph_stats");
        assert_eq!(stats.node_count, 1);
    }

    #[tokio::test]
    async fn enrichment_coverage_is_zero_for_an_unenriched_scope() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![a],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let coverage = api
            .enrichment_coverage(artifact)
            .await
            .expect("enrichment_coverage");
        assert_eq!(coverage.total_nodes, 1);
        assert_eq!(coverage.summarized_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }

    #[tokio::test]
    async fn enrichment_coverage_on_an_empty_scope_never_divides_by_zero() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let coverage = api
            .enrichment_coverage(artifact())
            .await
            .expect("enrichment_coverage");
        assert_eq!(coverage.total_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }

    #[tokio::test]
    async fn ingest_start_walks_and_parses_a_real_small_rust_fixture() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("lib.rs"),
            "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        let artifact = ArtifactRef::new("github.com/hylla-io/ingest-fixture", "main").unwrap();
        let run_id = api
            .ingest_start(IngestRequest {
                repo,
                artifact: artifact.clone(),
                version: 1,
            })
            .await
            .expect("ingest_start");

        let status = api.ingest_status(&run_id).await.expect("ingest_status");
        let summary = match status {
            IngestStatus::Completed(summary) => summary,
            other => panic!("expected Completed, got {other:?}"),
        };
        assert_eq!(summary.files_ingested, 1);
        assert!(summary.nodes_written > 0);

        let stats = api
            .graph_stats(Some(Scope::Artifact(artifact)))
            .await
            .expect("graph_stats");
        assert!(stats.nodes_by_kind.contains_key("code.function_item"));
    }

    #[tokio::test]
    async fn ingest_status_on_an_unknown_run_id_is_a_typed_not_found() {
        let storage = store().await;
        let api = LiveFeApi::new(storage);
        let err = api
            .ingest_status(&IngestRunId("does-not-exist".to_string()))
            .await
            .expect_err("unknown run id must error");
        assert!(matches!(err, FeError::IngestRunNotFound(_)));
    }

    #[tokio::test]
    async fn ingest_start_rejects_a_non_forward_re_ingest() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact =
            ArtifactRef::new("github.com/hylla-io/forward-guard-fixture", "main").unwrap();
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Version::new(5),
                },
            )
            .await
            .expect("seed prior version");

        let dir = TempDir::new().expect("tempdir");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let run_id = api
            .ingest_start(IngestRequest {
                repo,
                artifact,
                version: 1,
            })
            .await
            .expect("ingest_start always returns a run id");

        let status = api.ingest_status(&run_id).await.expect("ingest_status");
        assert!(matches!(status, IngestStatus::Failed(_)));
    }
}
