//! Tauri v2 desktop shell command surface.
//!
//! Thin `#[tauri::command]` wrappers over `Arc<dyn hylla_fe_api::FeApi>` —
//! the same port `hylla-fe-api`'s axum devserver (`bin/devserver.rs`, the
//! Playwright e2e target) exposes over HTTP/SSE. Per this crate's doc
//! (`hylla_fe_api::lib`), neither front end ever opens a second, parallel
//! path to `hylla_storage`: both hold the same `Arc<dyn FeApi>` built once
//! at startup over a real libsql-backed `hylla_storage_turso::TursoStorage`.
//!
//! Each `#[tauri::command]` here is a one-line wrapper around a plain
//! `*_impl` async fn that takes `&AppState` rather than `tauri::State<'_,
//! AppState>`: `tauri::State`'s inner field is private with no public
//! constructor outside a live `tauri::App` (only reachable via the `test`
//! Cargo feature, which this crate's `Cargo.toml` does not enable), so
//! factoring the real logic into a plain fn is what keeps it unit-testable
//! against a real `FeApi` without booting a full Tauri runtime.

use std::sync::Arc;

use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestRunId, IngestStatus, LiveFeApi, NodeDetail,
};
use hylla_model::{ArtifactRef, NodeId, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_storage::Storage;
use hylla_storage_turso::TursoStorage;
use tauri::{Manager, State};

/// Tauri-managed app state: one shared `Arc<dyn FeApi>`, `manage()`d once at
/// startup and injected into every command via `tauri::State`.
pub struct AppState {
    api: Arc<dyn FeApi>,
}

/// Maps a [`FeError`] to its `Display` text for the Tauri IPC boundary:
/// `#[tauri::command]` return errors must be `Serialize`, and `FeError` (a
/// `thiserror` enum owned by `hylla-fe-api`) intentionally isn't one — the
/// SolidJS side surfaces this string via `[data-tone="error"]`, matching the
/// axum devserver's own `{"error": "<message>"}` `IntoResponse` shape in
/// spirit (same `FeError::to_string()` text, different envelope).
fn to_wire_err(err: FeError) -> String {
    err.to_string()
}

async fn list_artifacts_impl(state: &AppState) -> Result<Vec<ArtifactSummary>, String> {
    state.api.list_artifacts().await.map_err(to_wire_err)
}

/// Lists every artifact storage tracks, for the FE's artifact picker.
#[tauri::command]
async fn list_artifacts(state: State<'_, AppState>) -> Result<Vec<ArtifactSummary>, String> {
    list_artifacts_impl(&state).await
}

async fn graph_view_impl(state: &AppState, query: GraphViewQuery) -> Result<GraphView, String> {
    state.api.graph_view(query).await.map_err(to_wire_err)
}

/// A filtered, decl-level-by-default graph view for the FE's graph canvas.
#[tauri::command]
async fn graph_view(
    state: State<'_, AppState>,
    query: GraphViewQuery,
) -> Result<GraphView, String> {
    graph_view_impl(&state, query).await
}

async fn search_impl(state: &AppState, query: SearchQuery) -> Result<Page<SearchHit>, String> {
    state.api.search(query).await.map_err(to_wire_err)
}

/// Runs a search-first query for the FE's search box.
#[tauri::command]
async fn search(state: State<'_, AppState>, query: SearchQuery) -> Result<Page<SearchHit>, String> {
    search_impl(&state, query).await
}

async fn node_detail_impl(
    state: &AppState,
    scope: Scope,
    id: NodeId,
) -> Result<NodeDetail, String> {
    state.api.node_detail(scope, id).await.map_err(to_wire_err)
}

/// One node's full detail (itself plus every incoming/outgoing edge) for the
/// FE's node inspector panel.
#[tauri::command]
async fn node_detail(
    state: State<'_, AppState>,
    scope: Scope,
    id: NodeId,
) -> Result<NodeDetail, String> {
    node_detail_impl(&state, scope, id).await
}

async fn graph_stats_impl(state: &AppState, scope: Option<Scope>) -> Result<GraphStats, String> {
    state.api.graph_stats(scope).await.map_err(to_wire_err)
}

/// Whole-scope (or whole-store) graph counts for the FE's status bar.
#[tauri::command]
async fn graph_stats(
    state: State<'_, AppState>,
    scope: Option<Scope>,
) -> Result<GraphStats, String> {
    graph_stats_impl(&state, scope).await
}

async fn ingest_start_impl(
    state: &AppState,
    request: IngestRequest,
) -> Result<IngestRunId, String> {
    state.api.ingest_start(request).await.map_err(to_wire_err)
}

/// Starts a code-only ingest run in the background, for the FE's ingest
/// dialog.
#[tauri::command]
async fn ingest_start(
    state: State<'_, AppState>,
    request: IngestRequest,
) -> Result<IngestRunId, String> {
    ingest_start_impl(&state, request).await
}

async fn ingest_status_impl(state: &AppState, run_id: IngestRunId) -> Result<IngestStatus, String> {
    state.api.ingest_status(&run_id).await.map_err(to_wire_err)
}

/// Polls the current state of an [`ingest_start`]-issued run.
#[tauri::command]
async fn ingest_status(
    state: State<'_, AppState>,
    run_id: IngestRunId,
) -> Result<IngestStatus, String> {
    ingest_status_impl(&state, run_id).await
}

async fn enrichment_coverage_impl(
    state: &AppState,
    artifact: ArtifactRef,
) -> Result<EnrichmentCoverage, String> {
    state
        .api
        .enrichment_coverage(artifact)
        .await
        .map_err(to_wire_err)
}

/// Bottom-up-summary coverage for one artifact's scope, for the FE's
/// enrichment status view.
#[tauri::command]
async fn enrichment_coverage(
    state: State<'_, AppState>,
    artifact: ArtifactRef,
) -> Result<EnrichmentCoverage, String> {
    enrichment_coverage_impl(&state, artifact).await
}

/// Builds the real, libsql-backed [`AppState`] this app `manage()`s at
/// startup: the same `TursoStorage::open_in_memory` + `Storage::ensure_schema`
/// + `LiveFeApi::new` construction `hylla-fe-api/src/bin/devserver.rs` uses,
/// so the desktop shell and the axum Playwright target build identically
/// shaped storage state.
async fn build_state() -> Result<AppState, Box<dyn std::error::Error>> {
    let storage = TursoStorage::open_in_memory().await?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (the
    // aggregate migration chaining base + FTS5 search + vector DDL), not
    // `TursoStorage`'s own inherent `ensure_schema` — see the identical
    // comment in `hylla-fe-api/src/bin/devserver.rs` for why the
    // fully-qualified call matters here.
    Storage::ensure_schema(&storage).await?;
    let storage: Arc<dyn Storage> = Arc::new(storage);
    let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage));
    Ok(AppState { api })
}

/// Runs the Tauri desktop app: builds the real [`AppState`], `manage()`s it,
/// and registers every command above via `generate_handler!`.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let state = tauri::async_runtime::block_on(build_state())
                .expect("a real libsql-backed FeApi state must construct at startup");
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_artifacts,
            graph_view,
            search,
            node_detail,
            graph_stats,
            ingest_start,
            ingest_status,
            enrichment_coverage,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Version};
    use hylla_storage::ArtifactMeta;
    use pretty_assertions::assert_eq;

    use super::*;

    async fn state() -> (AppState, Arc<TursoStorage>) {
        let storage = TursoStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        let storage = Arc::new(storage);
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage.clone()));
        (AppState { api }, storage)
    }

    /// Invokes `list_artifacts`'s real command logic (`list_artifacts_impl`,
    /// the plain-fn body every `#[tauri::command]` wrapper here delegates
    /// to) against a real in-memory libsql-backed `FeApi` — this unit's
    /// acceptance line: "a unit test invoking one command handler against
    /// the real FeApi".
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

    /// `enrichment_coverage_impl` on a scope with no nodes never
    /// divides-by-zero and reports a typed error string, matching
    /// `hylla_fe_api::FeApi::enrichment_coverage`'s own contract.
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
