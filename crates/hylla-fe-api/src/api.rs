//! The `FeApi` port: the trait the axum devserver (this crate's
//! `bin/devserver.rs`) and (later) the Tauri command shim both expose over
//! [`hylla_storage::Storage`].
//!
//! Per `docs/MVP_BUILD_PLAN.md` U7.1's acceptance line, this crate's `FeApi`
//! surface is exactly: artifacts list, `graph_view` (decl-level granularity,
//! folding info, and concept communities), `search`, node detail,
//! `graph_stats`, synchronous ingest, enrichment coverage. The fuller
//! seventeen-method sketch in `docs/RUST_REWRITE_EVALUATION.md` is a
//! later-wave superset, not this unit's scope.

use std::sync::Arc;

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
    SearchQuery, Snapshot,
};
use hylla_search::analytics::GraphStats;
use hylla_storage::{GraphHead, SnapshotVersion, Storage, StorageError};

use crate::dto::{
    ArtifactSummary, EnrichmentCoverage, FeError, GraphNode, GraphView, GraphViewEdge,
    GraphViewQuery, IngestRequest, IngestSummary, NodeDetail, passes_decl_level_filter,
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

    /// Cheap O(1) live-head marker for `scope` (or whole store when `None`):
    /// [`GraphHead`] open node/edge counts + max open snapshot via a single
    /// aggregate, NOT a node drain. The FE live-growth seam (F1): poll this
    /// cheaply, refetch the expensive [`FeApi::graph_view`] only when it
    /// moves — and it moves for ANY writer sharing the db (out-of-process
    /// MCP/CLI ingest, GDD commit), which a process-lifetime `ingest_status`
    /// signal structurally cannot observe.
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, FeError>;

    /// Runs a code-only ingest SYNCHRONOUSLY and returns its terminal
    /// [`IngestSummary`] — the call resolves only once the batch `apply`
    /// has landed (or the run has failed as `Err`). No background task, no
    /// run handle, no status polling: the returned summary IS the outcome,
    /// so a failure can never present as a silently-stuck run.
    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestSummary, FeError>;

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

/// Next COMMITTED ingest snapshot for `artifact` — band `N+1` where `N` is the
/// current max committed band, or `committed(1)` for a first ingest. MIRRORS
/// `hylla-cli`'s `cmd::ingest::next_committed_snapshot` (V6 reference): ingest-
/// count semantics so no fe-api ingest writes the raw sub-`SCALE` band-0
/// snapshot a GDD edit / reconcile sweep would treat as working-band residue
/// (DL-18). Fail-loud on any storage read error or band overflow.
async fn next_committed_snapshot(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<Snapshot, FeError> {
    let next_band = match storage.get_artifact(artifact).await {
        Ok(meta) => {
            let band = meta.latest_version.band();
            band.checked_add(1)
                .ok_or(hylla_model::ModelError::SnapshotBandOverflow { band })?
        }
        Err(StorageError::ArtifactNotFound(_)) => 1,
        Err(other) => return Err(FeError::Storage(other)),
    };
    Ok(Snapshot::committed(next_band)?)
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
///
/// Head bookkeeping lands through the ATOMIC band-monotonic
/// [`Storage::advance_artifact_latest_version`], NOT a blind
/// `upsert_artifact`: the old read-check-then-upsert idiom was BOTH a
/// lost-update race (two concurrent structural writers read the same head, the
/// LOWER band landing last silently regressed it) AND a `display_name` clobber
/// (every re-ingest reset a real display name back to the raw `artifact_id`).
/// A NON-COMMITTED `version` (working sub-sequence OR negative multiple of
/// SCALE) is rejected UP-FRONT (before any read/write) so the raw
/// `is_forward_from` guard stays coherent with the advance's band-compare
/// (DL-66, AF7(i)). The persisted head is likewise committedness-checked before
/// the forward compare — a polluted non-committed head would let the raw `>`
/// admit a same-band rewrite (M-D1b ruling 3). Both mirror the sibling
/// `hylla_ingest::pipeline` gates.
async fn run_code_ingest(
    storage: &dyn Storage,
    repo: &Utf8Path,
    artifact: ArtifactRef,
    version: Snapshot,
) -> Result<IngestSummary, FeError> {
    // Up-front committedness gate (DL-66 / M-D1b mirror of the sibling
    // `hylla_ingest::pipeline` gate): the ingest snapshot MUST be COMMITTED — a
    // NON-NEGATIVE integer multiple of SCALE. Two non-committed shapes are
    // rejected here, before any read or write, so a rejected ingest is a pure
    // no-op AND the raw `is_forward_from` guard below stays coherent with the
    // band-aware atomic advance (on committed values raw-compare ≡ band-compare):
    //   - `is_working()` (working sub-sequence, `% SCALE != 0`): would make the
    //     raw compare incoherent with the advance's band-compare.
    //   - `value() < 0` (negative multiple of SCALE, e.g. `Snapshot::new(-SCALE)`
    //     — `is_working()` is FALSE for it): `apply`'s working-band reject gives
    //     it NO protection, so admitted it would write rows then band-truncate at
    //     the advance leg and silently fail to move the head, leaving a
    //     same-snapshot re-ingest free to rewrite in place.
    // The public `ingest_start` path auto-derives a committed snapshot, so this
    // only trips a mis-constructed direct caller.
    if version.is_working() || version.value() < 0 {
        return Err(FeError::NonCommittedSnapshot {
            attempted: version.value(),
            scale: Snapshot::SCALE,
        });
    }

    match storage.get_artifact(&artifact).await {
        Ok(meta) => {
            let head = meta.latest_version;
            // M-D1b ruling 3 parity: the persisted head MUST itself be committed
            // for the raw-value forward compare to be coherent. A polluted/legacy
            // non-committed `latest_version` (working sub-seq or negative multiple
            // — only reachable via a raw out-of-band `upsert_artifact`) would let
            // the `>` compare admit a same-band committed re-ingest that then
            // REWRITES rows in place. Fail-loud, never silently trust it.
            if head.is_working() || head.value() < 0 {
                return Err(FeError::NonCommittedMeta {
                    current: head.value(),
                    scale: Snapshot::SCALE,
                });
            }
            if !version.is_forward_from(head) {
                return Err(FeError::Storage(StorageError::Backend(Box::new(
                    std::io::Error::other(format!(
                        "re-ingest rejected: version {} is not forward of current {} (forward-only ingest)",
                        version.value(),
                        head.value()
                    )),
                ))));
            }
        }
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

    // AF7(i): ATOMIC band-monotonic advance, NOT a blind `upsert_artifact`. The
    // single-statement advance folds read+band-compare+write into one op: it
    // takes `max(existing, candidate)` band (so a concurrent higher advance is
    // never regressed), PRESERVES an existing `display_name`, and SEEDS a fresh
    // row with `artifact_id`. The old `upsert_artifact{display_name:
    // artifact_id, latest_version: version}` did neither — a lost-update race +
    // a display_name clobber-back. Returned meta unused: monotonicity is the
    // point. A working-band candidate cannot reach here (gated up front).
    storage
        .advance_artifact_latest_version(&artifact, version)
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
}

impl LiveFeApi {
    /// Builds a `LiveFeApi` over `storage`. Callers are responsible for
    /// having already called `storage.ensure_schema()`.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self { storage }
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
        // SLIM projection (FE2A fork A): drop each node's heavy body — only
        // identity + kind glyph + fold/enrich flags reach the graph wire; the
        // full body lives on `node_detail`. `enriched` is a boolean presence
        // flag, NEVER the summary payload.
        let graph_nodes = nodes
            .into_iter()
            .map(|node| GraphNode {
                has_children: has_children_from.contains(&node.core.id),
                enriched: node.enrichment.is_some(),
                id: node.core.id,
                name: node.core.name.to_string(),
                kind: node.core.kind.to_string(),
            })
            .collect();

        // SLIM projection: drop per-edge provenance; keep endpoints + relation
        // label. Full provenance rides `node_detail`'s incoming/outgoing sets.
        let graph_edges = edges
            .into_iter()
            .map(|edge| GraphViewEdge {
                from: edge.from,
                to: edge.to,
                edge_family: edge.edge_family,
                relation_kind: edge.relation_kind.map(|r| r.to_string()),
            })
            .collect();

        let communities = if q.include_communities {
            hylla_search::analytics::get_community(self.storage.as_ref()).await?
        } else {
            Vec::new()
        };

        Ok(GraphView {
            nodes: graph_nodes,
            edges: graph_edges,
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
        // Whole-store dashboard = current HEAD, all open rows (incl any open
        // working-band). `graph_stats` is now snapshot-bounded (G14-B4a);
        // `At(i64::MAX)` selects exactly the open-window rows — identical to the
        // retired HEAD/`None` aggregate — since a closed row's `version_end` is
        // never past `i64::MAX`. A per-artifact pinned dashboard is a separate
        // FE surface, not this whole-store one.
        let at = hylla_model::SnapshotPredicate::At(hylla_model::Snapshot::new(i64::MAX));
        Ok(hylla_search::analytics::graph_stats(self.storage.as_ref(), scope, at).await?)
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, FeError> {
        Ok(self.storage.graph_head(scope).await?)
    }

    async fn ingest_start(&self, req: IngestRequest) -> Result<IngestSummary, FeError> {
        // Bit-pack the release identity FIRST — before ANY ingest write —
        // through the shared semver→`Version` encoding (the exact path CLI/MCP
        // use). A malformed string fails HERE, stranding no rows; a well-formed
        // one records byte-identically, so the `snapshot_versions.version` column
        // stays one encoding (else the V4 range resolver mis-orders).
        let version = hylla_model::release::Version::parse_semver(&req.version)?;

        // Snapshot = auto ingest-count committed band (DL-18) — mirrors the CLI /
        // MCP ingest path, so no fe-api ingest ever writes the raw sub-`SCALE`
        // band-0 `Snapshot::new(req.version)` a later GDD edit / reconcile sweep
        // would destroy. The caller's `req.version` is a release identity routed
        // to the write-once mapping below, NEVER the snapshot axis.
        let snapshot = next_committed_snapshot(self.storage.as_ref(), &req.artifact).await?;
        let summary = run_code_ingest(
            self.storage.as_ref(),
            &req.repo,
            req.artifact.clone(),
            snapshot,
        )
        .await?;
        self.storage
            .record_snapshot_version(
                &req.artifact,
                &SnapshotVersion {
                    snapshot,
                    // Explicit-semver fe-api ingest ⇒ SemverBitpack stamp
                    // (DL-25 Q1: no auto-git path on this surface).
                    version: Some(hylla_model::ReleaseStamp::semver(version)),
                    label: None,
                    git_hash: None,
                },
            )
            .await?;
        Ok(summary)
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
    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use camino::Utf8PathBuf;
    use futures::stream::BoxStream;
    use hylla_model::{
        ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, Node, NodeCore,
        NodeIdBuilder, SnapshotWindow,
    };
    use hylla_storage::{
        ArtifactMeta, CasExpectation, PromoteReport, PromoteWorking, ReconcileReport, VectorIndex,
        WorkingAdvance, WorkingAdvanceReport, WorkingSetOp,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;

    /// Observation spy over a REAL `Arc<dyn Storage>` (no behavioral mock — it
    /// delegates every call), counting how many times the DRAINING
    /// `nodes`/`edges` streams are opened. Used to prove the F1 poll marker
    /// `graph_head` stays O(1): it must route to `Storage::graph_head` and
    /// never open a node/edge drain.
    struct DrainSpy {
        inner: Arc<dyn Storage>,
        node_streams: AtomicUsize,
        edge_streams: AtomicUsize,
    }

    impl DrainSpy {
        fn new(inner: Arc<dyn Storage>) -> Self {
            Self {
                inner,
                node_streams: AtomicUsize::new(0),
                edge_streams: AtomicUsize::new(0),
            }
        }
        fn node_streams(&self) -> usize {
            self.node_streams.load(Ordering::SeqCst)
        }
        fn edge_streams(&self) -> usize {
            self.edge_streams.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl Storage for DrainSpy {
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            self.inner.ensure_schema().await
        }
        async fn upsert_artifact(
            &self,
            r: &ArtifactRef,
            m: &ArtifactMeta,
        ) -> Result<(), StorageError> {
            self.inner.upsert_artifact(r, m).await
        }
        async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
            self.inner.get_artifact(r).await
        }
        // Explicit forward: the trait DEFAULT is a fail-loud
        // `ArtifactAdvanceUnsupported`, so a missing forward would break any
        // ingest routed through this spy (D1c: run_code_ingest now advances the
        // head atomically instead of a blind upsert). Delegates to the real
        // band-aware op on the wrapped store.
        async fn advance_artifact_latest_version(
            &self,
            r: &ArtifactRef,
            candidate: Snapshot,
        ) -> Result<ArtifactMeta, StorageError> {
            self.inner
                .advance_artifact_latest_version(r, candidate)
                .await
        }
        async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
            self.inner.delete_artifact(r).await
        }
        async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
            self.inner.list_artifacts().await
        }
        async fn record_snapshot_version(
            &self,
            r: &ArtifactRef,
            mapping: &SnapshotVersion,
        ) -> Result<(), StorageError> {
            self.inner.record_snapshot_version(r, mapping).await
        }
        async fn snapshot_versions(
            &self,
            r: &ArtifactRef,
        ) -> Result<Vec<SnapshotVersion>, StorageError> {
            self.inner.snapshot_versions(r).await
        }
        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
            self.inner.apply(cs).await
        }
        async fn apply_cas(
            &self,
            cs: ChangeSet,
            expect: CasExpectation,
        ) -> Result<ApplyReport, StorageError> {
            self.inner.apply_cas(cs, expect).await
        }
        async fn advance_working(
            &self,
            req: WorkingAdvance,
        ) -> Result<WorkingAdvanceReport, StorageError> {
            self.inner.advance_working(req).await
        }
        async fn advance_working_set(
            &self,
            ops: Vec<WorkingSetOp>,
        ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
            self.inner.advance_working_set(ops).await
        }
        async fn max_working_seq_in_band(
            &self,
            scope: &Scope,
            id: &NodeId,
            band: i64,
        ) -> Result<Option<i64>, StorageError> {
            self.inner.max_working_seq_in_band(scope, id, band).await
        }
        async fn promote_working(
            &self,
            req: PromoteWorking,
        ) -> Result<PromoteReport, StorageError> {
            self.inner.promote_working(req).await
        }
        async fn reconcile_working_band(
            &self,
            r: &ArtifactRef,
            head_band: i64,
        ) -> Result<ReconcileReport, StorageError> {
            self.inner.reconcile_working_band(r, head_band).await
        }
        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
            self.inner.get_node(scope, id).await
        }
        fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
            self.node_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.nodes(q)
        }
        async fn nodes_page(
            &self,
            q: NodeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Result<Page<Node>, StorageError> {
            self.inner.nodes_page(q, limit, after).await
        }
        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            self.edge_streams.fetch_add(1, Ordering::SeqCst);
            self.inner.edges(q)
        }
        async fn edges_page(
            &self,
            q: EdgeQuery,
            limit: NonZeroU32,
            after: Option<Cursor>,
        ) -> Result<Page<Edge>, StorageError> {
            self.inner.edges_page(q, limit, after).await
        }
        async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
            self.inner.dep_drift(r).await
        }
        async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
            self.inner.graph_head(scope).await
        }
        async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
            self.inner.search(q).await
        }
        fn vector(&self) -> Option<&dyn VectorIndex> {
            self.inner.vector()
        }
    }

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
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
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
                    latest_version: Snapshot::new(1),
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
        assert_eq!(view.nodes[0].id, visible.core.id);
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
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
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
            .find(|n| n.id == parent.core.id)
            .expect("parent present");
        assert!(parent_view.has_children);
        let child_view = view
            .nodes
            .iter()
            .find(|n| n.id == child.core.id)
            .expect("child present");
        assert!(!child_view.has_children);
    }

    /// FE2A serde-shape lock: the SLIM graph-view projection drops each node's
    /// heavy body and each edge's provenance from the wire, and `enriched` is a
    /// boolean presence flag set IFF the source node carries enrichment. Locks
    /// the fork-A contract so a future full-`Node`/`Edge` re-flatten regresses
    /// here, not silently on the FE.
    #[tokio::test]
    async fn graph_view_wire_shape_is_slim_and_enriched_tracks_presence() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let plain = node(&artifact, "file.rs", "code.File", "file.rs");
        let mut enriched = node(&artifact, "file.rs#fn", "code.function_item", "fn");
        enriched.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "fn summary".to_string(),
        });
        let contains = hylla_model::Edge {
            from: plain.core.id.clone(),
            to: enriched.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![plain.clone(), enriched.clone()],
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

        let v = serde_json::to_value(&view).expect("serialize");

        // Node wire: exactly the slim key set — NO heavy body keys.
        let node0 = &v["nodes"][0];
        for absent in [
            "content",
            "scope",
            "locator",
            "version",
            "enrichment",
            "core",
            "node",
        ] {
            assert!(
                node0.get(absent).is_none(),
                "slim node must NOT carry `{absent}` key, got {node0}"
            );
        }
        for present in ["id", "name", "kind", "has_children", "enriched"] {
            assert!(
                node0.get(present).is_some(),
                "slim node must carry `{present}` key, got {node0}"
            );
        }

        // Edge wire: endpoints + family + relation_kind only — NO provenance.
        let edge0 = &v["edges"][0];
        for absent in [
            "scope",
            "algo_provenance",
            "confidence",
            "confidence_tier",
            "veracity",
            "version",
        ] {
            assert!(
                edge0.get(absent).is_none(),
                "slim edge must NOT carry `{absent}` key, got {edge0}"
            );
        }
        for present in ["from", "to", "edge_family", "relation_kind"] {
            assert!(
                edge0.get(present).is_some(),
                "slim edge must carry `{present}` key, got {edge0}"
            );
        }

        // `enriched` tracks enrichment presence exactly.
        let enriched_view = view
            .nodes
            .iter()
            .find(|n| n.id == enriched.core.id)
            .expect("enriched node present");
        assert!(enriched_view.enriched, "enriched:true iff enrichment set");
        let plain_view = view
            .nodes
            .iter()
            .find(|n| n.id == plain.core.id)
            .expect("plain node present");
        assert!(!plain_view.enriched, "unenriched node ⇒ enriched:false");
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
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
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
        let summary = api
            .ingest_start(IngestRequest {
                repo,
                artifact: artifact.clone(),
                version: "0.0.1".into(),
            })
            .await
            .expect("ingest_start returns the terminal summary synchronously");
        assert_eq!(summary.files_ingested, 1);
        assert!(summary.nodes_written > 0);

        // DL-18: the snapshot is auto-derived at the COMMITTED band (never the
        // caller's raw `version`), so the artifact head + every node row land on
        // the committed(1) boundary (`% SCALE == 0`), not a sub-`SCALE` band-0
        // value a later GDD edit / reconcile sweep would destroy.
        assert_eq!(
            storage
                .get_artifact(&artifact)
                .await
                .unwrap()
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "first ingest lands committed band 1"
        );
        let mut node_stream = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            ..Default::default()
        });
        let mut saw_node = false;
        while let Some(node) = node_stream.next().await {
            saw_node = true;
            let vs = node.unwrap().version.version_start.value();
            assert!(
                Snapshot::new(vs).is_committed(),
                "node {vs} on a committed boundary"
            );
            assert_eq!(vs, Snapshot::committed(1).unwrap().value());
        }
        assert!(saw_node, "ingest wrote nodes");

        let stats = api
            .graph_stats(Some(Scope::Artifact(artifact)))
            .await
            .expect("graph_stats");
        assert!(stats.nodes_by_kind.contains_key("code.function_item"));
    }

    /// G-encoding: a fe-api-recorded release version is bit-packed through the
    /// SAME shared encoding CLI/MCP use, so the stored `snapshot_versions.
    /// version` equals `Version::from_semver(..)` byte-for-byte. Pre-fix the raw
    /// caller `i64` was stored un-packed, mixing encodings in one column.
    #[tokio::test]
    async fn fe_api_release_version_bitpacks_identically_to_cli() {
        use hylla_model::ReleaseStamp;
        use hylla_model::release::Version;
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-encoding", "main").unwrap();

        api.ingest_start(IngestRequest {
            repo,
            artifact: artifact.clone(),
            version: "1.2.3".into(),
        })
        .await
        .expect("ingest_start");

        let rows = storage
            .snapshot_versions(&artifact)
            .await
            .expect("snapshot_versions");
        assert_eq!(rows.len(), 1, "one mapping row recorded");
        assert_eq!(
            rows[0].version,
            Some(ReleaseStamp::semver(Version::from_semver(1, 2, 3).unwrap())),
            "fe-api-recorded version == CLI SemverBitpack stamp"
        );
    }

    /// G-encoding: a malformed release string is rejected UP-FRONT — before any
    /// ingest write — leaving NO ingested artifact and NO mapping row. Locks the
    /// "disk/graph mutation must not precede a rejectable parse" ordering.
    #[tokio::test]
    async fn fe_api_malformed_release_version_records_no_mapping_row() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let artifact = ArtifactRef::new("github.com/hylla-io/fe-bad-encoding", "main").unwrap();

        let err = api
            .ingest_start(IngestRequest {
                repo,
                artifact: artifact.clone(),
                version: "1.2".into(),
            })
            .await
            .expect_err("malformed release version must be a loud reject");
        assert!(
            matches!(err, FeError::ReleaseVersion(_)),
            "typed ReleaseVersion reject, got {err:?}"
        );
        assert!(
            matches!(
                storage.get_artifact(&artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "malformed version left no ingested artifact"
        );
        assert!(
            storage
                .snapshot_versions(&artifact)
                .await
                .expect("snapshot_versions")
                .is_empty(),
            "malformed version left no mapping row"
        );
    }

    /// F1 through the real FE path: `graph_head` before an ingest is the
    /// empty marker; after, its counts + `max_snapshot` have grown — the exact
    /// change signal the FE polls to decide whether to refetch `graph_view`.
    #[tokio::test]
    async fn graph_head_grows_across_a_real_ingest() {
        let storage = store().await;
        let api = LiveFeApi::new(storage.clone());
        let artifact = ArtifactRef::new("github.com/hylla-io/head-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let before = api.graph_head(Some(scope.clone())).await.expect("head");
        assert_eq!(before, GraphHead::default(), "empty store = zero marker");

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        api.ingest_start(IngestRequest {
            repo,
            artifact,
            version: "0.0.1".into(),
        })
        .await
        .expect("ingest_start");

        let after = api.graph_head(Some(scope)).await.expect("head");
        assert!(after.node_count > 0, "ingest grew the node count");
        assert!(
            after.max_snapshot > before.max_snapshot,
            "ingest advanced max_snapshot"
        );
    }

    /// `graph_head` is the CHEAP poll target: locked by an observation spy
    /// (real-storage-backed, per the no-behavioral-mocks rule) proving
    /// `LiveFeApi::graph_head` routes to the O(1) `Storage::graph_head`
    /// aggregate and NEVER opens the draining `nodes`/`edges` streams
    /// `graph_view`/`graph_stats` use — the property that lets the FE poll it
    /// frequently.
    #[tokio::test]
    async fn graph_head_never_opens_a_node_or_edge_drain() {
        let real = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        real.apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node(&artifact, "a.rs", "code.Function", "a")],
            edges: Vec::new(),
        })
        .await
        .expect("apply");

        let spy = Arc::new(DrainSpy::new(real));
        let api = LiveFeApi::new(spy.clone());
        let head = api.graph_head(Some(scope)).await.expect("graph_head");
        assert_eq!(head.node_count, 1);
        assert_eq!(
            spy.node_streams(),
            0,
            "graph_head must NOT open a node drain"
        );
        assert_eq!(
            spy.edge_streams(),
            0,
            "graph_head must NOT open an edge drain"
        );
    }

    /// The forward-only guard in [`run_code_ingest`] is auto-satisfied by the
    /// ingest-count snapshot through `ingest_start` (always band `N+1`), so it is
    /// exercised directly here: a deliberately non-forward snapshot handed to
    /// `run_code_ingest` is a LOUD `Err`, never a silent no-op — the guard the
    /// public path relies on structurally.
    #[tokio::test]
    async fn run_code_ingest_rejects_a_non_forward_snapshot() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/forward-guard-fixture", "main").unwrap();
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Snapshot::committed(3).unwrap(),
                },
            )
            .await
            .expect("seed prior committed band 3");

        let dir = TempDir::new().expect("tempdir");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let err = run_code_ingest(
            storage.as_ref(),
            &repo,
            artifact,
            Snapshot::committed(2).unwrap(),
        )
        .await
        .expect_err("a non-forward snapshot must be rejected");
        assert!(matches!(err, FeError::Storage(_)));
    }

    /// D1c blind-upsert revert MUST fail here: a forward re-ingest goes through
    /// the ATOMIC `advance_artifact_latest_version`, which PRESERVES a real
    /// `display_name`. The superseded `upsert_artifact{display_name:
    /// artifact_id}` clobbered it back to the raw `artifact_id` on every
    /// re-ingest — this assertion catches exactly that regression.
    #[tokio::test]
    async fn re_ingest_preserves_a_real_display_name() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/display-name-fixture", "main").unwrap();
        // Seed a HUMAN-chosen display name at committed band 1 (what an FE
        // rename / metadata write would set — never the raw artifact_id).
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "Human Chosen Name".to_string(),
                    latest_version: Snapshot::committed(1).unwrap(),
                },
            )
            .await
            .expect("seed real display_name");

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // Forward re-ingest at committed band 2.
        run_code_ingest(
            storage.as_ref(),
            &repo,
            artifact.clone(),
            Snapshot::committed(2).unwrap(),
        )
        .await
        .expect("forward re-ingest");

        let meta = storage.get_artifact(&artifact).await.expect("get_artifact");
        assert_eq!(
            meta.display_name, "Human Chosen Name",
            "atomic advance PRESERVES display_name (blind upsert clobbered it to artifact_id)"
        );
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(2).unwrap(),
            "head advanced to the new committed band"
        );
    }

    /// A working-band (non-committed) ingest snapshot is a LOUD typed reject
    /// BEFORE any write — `apply` never runs, no artifact row lands. Keeps the
    /// raw forward guard coherent with the band-aware atomic advance (DL-66).
    #[tokio::test]
    async fn run_code_ingest_rejects_a_non_committed_snapshot() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/committed-guard-fixture", "main").unwrap();

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // `working(1, 5)` = `1_000_005` (% SCALE != 0) — a GDD working-band value
        // that must never be an ingest snapshot.
        let working = Snapshot::working(1, 5).unwrap();
        let err = run_code_ingest(storage.as_ref(), &repo, artifact.clone(), working)
            .await
            .expect_err("a working-band snapshot must be rejected up front");
        assert!(
            matches!(err, FeError::NonCommittedSnapshot { attempted, .. } if attempted == working.value()),
            "typed NonCommittedSnapshot reject, got {err:?}"
        );
        assert!(
            matches!(
                storage.get_artifact(&artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "reject preceded every write: no artifact row"
        );
    }

    /// PARITY FALSIFIER (was previously ADMITTED): a NEGATIVE exact-band
    /// snapshot (`Snapshot::new(-SCALE)` — `is_working()` FALSE, so the old
    /// `if version.is_working()` gate let it through and `apply` applied it as
    /// head) is a LOUD typed reject BEFORE any write. Mirrors the sibling
    /// `hylla_ingest::pipeline` `value() < 0` arm.
    #[tokio::test]
    async fn run_code_ingest_rejects_a_negative_band_snapshot() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/negative-band-fixture", "main").unwrap();

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // `-SCALE` = a negative multiple of SCALE: `% SCALE == 0` (so `is_working`
        // is FALSE) yet not a committed band — the exact shape the old gate missed.
        let negative = Snapshot::new(-Snapshot::SCALE);
        assert!(!negative.is_working(), "negative band is NOT is_working");
        let err = run_code_ingest(storage.as_ref(), &repo, artifact.clone(), negative)
            .await
            .expect_err("a negative-band snapshot must be rejected up front");
        assert!(
            matches!(err, FeError::NonCommittedSnapshot { attempted, .. } if attempted == negative.value()),
            "typed NonCommittedSnapshot reject, got {err:?}"
        );
        assert!(
            matches!(
                storage.get_artifact(&artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "reject preceded every write: no artifact row"
        );
    }

    /// PARITY FALSIFIER (was previously ABSENT): a persisted head that is itself
    /// NON-COMMITTED (a negative multiple of SCALE, only reachable via a raw
    /// out-of-band `upsert_artifact`) is a LOUD `NonCommittedMeta` reject — NOT
    /// a silent same-band rewrite. Pre-fix, `run_code_ingest` ran
    /// `is_forward_from` on the UNVALIDATED head: a committed `version` compares
    /// `>` a negative head, so the ingest would have been ADMITTED and rewritten
    /// rows. Mirrors the sibling `hylla_ingest::pipeline` `NonCommittedMeta` arm.
    #[tokio::test]
    async fn run_code_ingest_rejects_a_non_committed_persisted_head() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/polluted-head-fixture", "main").unwrap();
        // Seed a POLLUTED non-committed head (`-SCALE`) via the raw upsert — the
        // only path that can persist a non-committed `latest_version`.
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Snapshot::new(-Snapshot::SCALE),
                },
            )
            .await
            .expect("seed polluted non-committed head");

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");

        // A COMMITTED, forward-looking candidate: it compares `>` the negative
        // head, so WITHOUT the meta guard it would be admitted and rewrite rows.
        let candidate = Snapshot::committed(1).unwrap();
        let err = run_code_ingest(storage.as_ref(), &repo, artifact.clone(), candidate)
            .await
            .expect_err("a non-committed persisted head must be rejected");
        assert!(
            matches!(err, FeError::NonCommittedMeta { current, .. } if current == -Snapshot::SCALE),
            "typed NonCommittedMeta reject, got {err:?}"
        );
        // The polluted head is UNCHANGED — the reject preceded any apply/advance.
        assert_eq!(
            storage
                .get_artifact(&artifact)
                .await
                .expect("meta")
                .latest_version,
            Snapshot::new(-Snapshot::SCALE),
            "reject preceded every write: head untouched"
        );
    }
}
