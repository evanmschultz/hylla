//! Hylla FE seam grafted onto the terax shell.
//!
//! Thin `#[tauri::command]` wrappers over `Arc<dyn hylla_fe_api::FeApi>` — the
//! same port `hylla-fe-api`'s axum devserver (the Playwright e2e target)
//! exposes over HTTP/SSE. Both front ends hold ONE `Arc<dyn FeApi>` built once
//! at startup over a real libsql-backed `LibsqlStorage`; neither opens a second
//! path to `hylla_storage`.
//!
//! Each command is a one-liner over a plain `*_impl` fn taking `&HyllaState`
//! (not `tauri::State`) — `tauri::State`'s inner field has no public ctor
//! outside a live `tauri::App`, so plain-fn bodies stay unit-testable against a
//! real `FeApi` without booting Tauri. Registered from terax's `run()` via an
//! additive `.manage()` + `generate_handler!` block; terax modules untouched.

use std::sync::Arc;

use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestRunId, IngestStatus, LiveFeApi, NodeDetail,
};
use hylla_model::{ArtifactRef, NodeId, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;
use tauri::State;

/// Tauri-managed Hylla state: one shared `Arc<dyn FeApi>`, `manage()`d once at
/// startup and injected into every Hylla command via `tauri::State`.
pub struct HyllaState {
    api: Arc<dyn FeApi>,
}

/// Maps [`FeError`] to its `Display` text for the IPC boundary: command errors
/// must be `Serialize`; `FeError` (thiserror, owned by `hylla-fe-api`) isn't —
/// the React side surfaces this string via `[data-tone="error"]`.
fn to_wire_err(err: FeError) -> String {
    err.to_string()
}

async fn list_artifacts_impl(state: &HyllaState) -> Result<Vec<ArtifactSummary>, String> {
    state.api.list_artifacts().await.map_err(to_wire_err)
}

/// Lists every artifact storage tracks, for the FE's artifact picker.
#[tauri::command]
pub async fn hylla_list_artifacts(
    state: State<'_, HyllaState>,
) -> Result<Vec<ArtifactSummary>, String> {
    list_artifacts_impl(&state).await
}

async fn graph_view_impl(state: &HyllaState, query: GraphViewQuery) -> Result<GraphView, String> {
    state.api.graph_view(query).await.map_err(to_wire_err)
}

/// A filtered, decl-level-by-default graph view for the FE's graph canvas.
#[tauri::command]
pub async fn hylla_graph_view(
    state: State<'_, HyllaState>,
    query: GraphViewQuery,
) -> Result<GraphView, String> {
    graph_view_impl(&state, query).await
}

async fn search_impl(state: &HyllaState, query: SearchQuery) -> Result<Page<SearchHit>, String> {
    state.api.search(query).await.map_err(to_wire_err)
}

/// Runs a search-first query for the FE's search box.
#[tauri::command]
pub async fn hylla_search(
    state: State<'_, HyllaState>,
    query: SearchQuery,
) -> Result<Page<SearchHit>, String> {
    search_impl(&state, query).await
}

async fn node_detail_impl(
    state: &HyllaState,
    scope: Scope,
    id: NodeId,
) -> Result<NodeDetail, String> {
    state.api.node_detail(scope, id).await.map_err(to_wire_err)
}

/// One node's full detail (itself plus every incoming/outgoing edge) for the
/// FE's node inspector panel.
#[tauri::command]
pub async fn hylla_node_detail(
    state: State<'_, HyllaState>,
    scope: Scope,
    id: NodeId,
) -> Result<NodeDetail, String> {
    node_detail_impl(&state, scope, id).await
}

async fn graph_stats_impl(state: &HyllaState, scope: Option<Scope>) -> Result<GraphStats, String> {
    state.api.graph_stats(scope).await.map_err(to_wire_err)
}

/// Whole-scope (or whole-store) graph counts for the FE's status bar.
#[tauri::command]
pub async fn hylla_graph_stats(
    state: State<'_, HyllaState>,
    scope: Option<Scope>,
) -> Result<GraphStats, String> {
    graph_stats_impl(&state, scope).await
}

async fn ingest_start_impl(
    state: &HyllaState,
    request: IngestRequest,
) -> Result<IngestRunId, String> {
    state.api.ingest_start(request).await.map_err(to_wire_err)
}

/// Starts a code-only ingest run in the background, for the FE's ingest dialog.
#[tauri::command]
pub async fn hylla_ingest_start(
    state: State<'_, HyllaState>,
    request: IngestRequest,
) -> Result<IngestRunId, String> {
    ingest_start_impl(&state, request).await
}

async fn ingest_status_impl(
    state: &HyllaState,
    run_id: IngestRunId,
) -> Result<IngestStatus, String> {
    state.api.ingest_status(&run_id).await.map_err(to_wire_err)
}

/// Polls the current state of a [`hylla_ingest_start`]-issued run.
#[tauri::command]
pub async fn hylla_ingest_status(
    state: State<'_, HyllaState>,
    run_id: IngestRunId,
) -> Result<IngestStatus, String> {
    ingest_status_impl(&state, run_id).await
}

async fn enrichment_coverage_impl(
    state: &HyllaState,
    artifact: ArtifactRef,
) -> Result<EnrichmentCoverage, String> {
    state
        .api
        .enrichment_coverage(artifact)
        .await
        .map_err(to_wire_err)
}

/// Bottom-up-summary coverage for one artifact's scope, for the FE's enrichment
/// status view.
#[tauri::command]
pub async fn hylla_enrichment_coverage(
    state: State<'_, HyllaState>,
    artifact: ArtifactRef,
) -> Result<EnrichmentCoverage, String> {
    enrichment_coverage_impl(&state, artifact).await
}

/// Builds the real, libsql-backed [`HyllaState`] the shell `manage()`s at
/// startup: same `open_in_memory` + `Storage::ensure_schema` + `LiveFeApi::new`
/// construction the axum Playwright target uses, so shell and devserver build
/// identically shaped storage state.
///
// NOTE(persistence-lane): `open_in_memory()` is the slice-one placeholder —
// the persistence lane replaces this with a `hylla-config`-resolved on-disk
// `hylla.db` (platform app_data_dir + `-dev` suffix). Left in-memory for now.
async fn build_state() -> Result<HyllaState, Box<dyn std::error::Error>> {
    let storage = LibsqlStorage::open_in_memory().await?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (aggregate
    // base + FTS5 + vector DDL), not `LibsqlStorage`'s inherent `ensure_schema`.
    Storage::ensure_schema(&storage).await?;
    let storage: Arc<dyn Storage> = Arc::new(storage);
    let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage));
    Ok(HyllaState { api })
}

/// Blocks the setup thread to build the real [`HyllaState`] — called from
/// terax's `run()` setup, `.manage()`d alongside terax's own states.
///
/// Panics if a real libsql-backed `FeApi` can't construct at startup: the shell
/// has no meaningful degraded mode without its graph backend.
pub fn init_state() -> HyllaState {
    tauri::async_runtime::block_on(build_state())
        .expect("a real libsql-backed FeApi state must construct at startup")
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Version};
    use hylla_storage::ArtifactMeta;

    use super::*;

    async fn state() -> (HyllaState, Arc<LibsqlStorage>) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        let storage = Arc::new(storage);
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage.clone()));
        (HyllaState { api }, storage)
    }

    /// Invokes `hylla_list_artifacts`'s real logic against a real in-memory
    /// libsql-backed `FeApi` — one command handler exercised end-to-end.
    #[tokio::test]
    async fn list_artifacts_command_reports_every_tracked_artifact_via_a_real_fe_api() {
        let (state, storage) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/tauri-shell-fixture", "main").unwrap();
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

        let rows = list_artifacts_impl(&state)
            .await
            .expect("list_artifacts_impl");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].artifact, artifact);
        assert_eq!(rows[0].meta.display_name, "fixture");
    }

    /// `enrichment_coverage_impl` on an empty scope never divides-by-zero and
    /// reports zeroed coverage, matching `FeApi::enrichment_coverage`.
    #[tokio::test]
    async fn enrichment_coverage_command_is_zero_for_an_empty_scope() {
        let (state, _storage) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/coverage-fixture", "main").unwrap();

        let coverage = enrichment_coverage_impl(&state, artifact)
            .await
            .expect("enrichment_coverage_impl");
        assert_eq!(coverage.total_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }
}
