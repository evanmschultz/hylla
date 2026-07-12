//! Tauri v2 desktop shell command surface.
//!
//! Thin `#[tauri::command]` wrappers over `Arc<dyn hylla_fe_api::FeApi>` —
//! the same port `hylla-fe-api`'s axum devserver (`bin/devserver.rs`, the
//! Playwright e2e target) exposes over HTTP/SSE. Per this crate's doc
//! (`hylla_fe_api::lib`), neither front end ever opens a second, parallel
//! path to `hylla_storage`: both hold the same `Arc<dyn FeApi>` built once
//! at startup over a real libsql-backed `hylla_storage_libsql::LibsqlStorage`.
//!
//! Each `#[tauri::command]` here is a one-line wrapper around a plain
//! `*_impl` async fn that takes `&AppState` rather than `tauri::State<'_,
//! AppState>`: `tauri::State`'s inner field is private with no public
//! constructor outside a live `tauri::App` (only reachable via the `test`
//! Cargo feature, which this crate's `Cargo.toml` does not enable), so
//! factoring the real logic into a plain fn is what keeps it unit-testable
//! against a real `FeApi` without booting a full Tauri runtime.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, resolve_data_dirs};
use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestRunId, IngestStatus, LiveFeApi, NodeDetail,
};
use hylla_model::{ArtifactRef, NodeId, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_settings::SettingsDb;
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;
use tauri::{Manager, State};

/// Tauri-managed app state: one shared `Arc<dyn FeApi>` plus the open
/// `settings.db` handle, `manage()`d once at startup and injected into every
/// command via `tauri::State`.
pub struct AppState {
    api: Arc<dyn FeApi>,
    /// The migrated `settings.db` handle, held open for the app's lifetime so
    /// the persistent seam (harness tuples / prompt templates / workflow defs,
    /// HYLLA.md §1 persistence split) stays live. No command reads it yet —
    /// the harness/workflow crates that consume it land later — so it is
    /// unused-but-alive by design, not dead code.
    #[allow(dead_code)]
    settings: SettingsDb,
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

/// Builds the config cascade that governs on-disk path resolution: env-only
/// (`Layer::from_env`), the `HYLLA_DATA_DIR` / `HYLLA_STORAGE__DB_PATH` escape
/// hatches HYLLA.md §1's persistence split promises. No defaults/TOML layer is
/// needed — [`resolve_data_dirs`] reads only `data_dir` + `storage.db_path`,
/// both optional (absence = fall through to the Tauri-fed base).
fn build_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_env());
    cascade
}

/// PERSISTENT-SEAM entry point (SPEC §14.3 / HYLLA.md §1 persistence split):
/// builds the real, on-disk-backed [`AppState`] from an optional Tauri-fed
/// `app_data_dir`.
///
/// A PURE function of `app_data_dir` + process env — takes no `tauri::App`, so
/// it is unit-testable without a live Tauri runtime (acceptance (a)). Path
/// authority lives ENTIRELY in `hylla-config`: `hylla_config::resolve_data_dirs`
/// maps the fed base (or, absent it, the platform default) to the corpus
/// `hylla.db` + `settings.db` under one root, appending a `-dev` leaf suffix in
/// debug builds so repo-cloners never collide with an installed release
/// (acceptance (b)). This shell NEVER computes paths itself.
///
/// SEAM CONTRACT (must survive the terax `app/` swap):
/// - The Tauri bundle `identifier` MUST stay `io.hylla.app` — it is what
///   `app.path().app_data_dir()` derives the fed base from, and
///   `hylla_config::HYLLA_APP_ID` (the platform-default leaf) must match it so
///   a fed base and the CLI's platform default resolve to the SAME root.
/// - `src-tauri` path-deps `hylla-config` + `hylla-storage-libsql` +
///   `hylla-settings` — the seam is these three, nothing terax-specific.
///
/// Creates the resolved root dir (Tauri does not guarantee `app_data_dir`
/// exists on first run) before opening either db, so a fresh install is a loud
/// create, never a silent open-failure.
async fn build_state_with(
    app_data_dir: Option<Utf8PathBuf>,
) -> Result<AppState, Box<dyn std::error::Error>> {
    let cascade = build_cascade();
    let dirs = resolve_data_dirs(&cascade, app_data_dir.as_deref())?;

    // Tauri's `app_data_dir` (and the platform default) may not exist yet;
    // `settings.db` always lands under `root` and the default `hylla.db` too,
    // so materialize the root before any open. create_dir_all is idempotent.
    std::fs::create_dir_all(dirs.root.path.as_std_path())?;

    let storage = LibsqlStorage::open_local(&dirs.corpus_db.path).await?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (the
    // aggregate migration chaining base + FTS5 search + vector DDL), not
    // `LibsqlStorage`'s own inherent `ensure_schema` — see the identical
    // comment in `hylla-fe-api/src/bin/devserver.rs` for why the
    // fully-qualified call matters here.
    Storage::ensure_schema(&storage).await?;
    let storage: Arc<dyn Storage> = Arc::new(storage);

    // Open + migrate `settings.db` at the same persistent root; the handle is
    // held on `AppState` for the app's lifetime.
    let settings = SettingsDb::open(&dirs.settings_db.path).await?;

    let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage));
    Ok(AppState { api, settings })
}

/// Runs the Tauri desktop app: resolves the real platform `app_data_dir`,
/// builds the persistent [`AppState`] via [`build_state_with`], `manage()`s it,
/// and registers every command above via `generate_handler!`.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Feed the REAL platform `app_data_dir` (derived from the
            // `io.hylla.app` bundle identifier) into the pure builder; a
            // non-UTF-8 data dir is a loud typed error, never a guessed path.
            let app_data_dir = app.path().app_data_dir()?;
            let app_data_dir = Utf8PathBuf::from_path_buf(app_data_dir)
                .map_err(|p| format!("non-UTF-8 app_data_dir: {}", p.display()))?;
            let state = tauri::async_runtime::block_on(build_state_with(Some(app_data_dir)))
                .expect("a real on-disk libsql-backed FeApi state must construct at startup");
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
    use hylla_config::PathProvenance;
    use hylla_model::{ArtifactRef, Version};
    use hylla_storage::ArtifactMeta;

    use super::*;

    async fn state() -> (AppState, Arc<LibsqlStorage>) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        let storage = Arc::new(storage);
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage.clone()));
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        (AppState { api, settings }, storage)
    }

    /// Acceptance (a): `build_state_with(Some(base))` twice sequentially, with
    /// an on-disk write between the two, and the second open reads the first
    /// session's persisted corpus write — proving the seam is real on-disk
    /// libsql, not the retired `open_in_memory`. The between-write goes through
    /// a direct `LibsqlStorage` handle (not the `FeApi`) because `FeApi` has no
    /// cheap non-ingest corpus write path.
    #[tokio::test]
    async fn build_state_with_persists_corpus_writes_across_sequential_reopens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");

        // Session one: materialize the persistent db + schema on disk.
        let state1 = build_state_with(Some(base.clone())).await.expect("open 1");
        assert!(
            list_artifacts_impl(&state1).await.expect("list 1").is_empty(),
            "fresh corpus starts empty"
        );
        drop(state1);

        // A prior session writes to the SAME persistent corpus db, then closes.
        {
            let storage = LibsqlStorage::open_local(&dirs.corpus_db.path)
                .await
                .expect("open corpus");
            Storage::ensure_schema(&storage).await.expect("schema");
            let artifact = ArtifactRef::new("github.com/hylla-io/persist-fixture", "main").unwrap();
            storage
                .upsert_artifact(
                    &artifact,
                    &ArtifactMeta {
                        display_name: "persist".to_string(),
                        latest_version: Version::new(1),
                    },
                )
                .await
                .expect("upsert");
        }

        // Session two: the same seam sees session one's persisted write.
        let state2 = build_state_with(Some(base)).await.expect("open 2");
        let rows = list_artifacts_impl(&state2).await.expect("list 2");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].meta.display_name, "persist");
    }

    /// Acceptance (b): a debug build resolves a `-dev`-suffixed root under the
    /// fed base, and `build_state_with` actually materializes both dbs there.
    #[tokio::test]
    async fn build_state_with_resolves_dev_suffixed_root_and_creates_both_dbs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");

        let _state = build_state_with(Some(base)).await.expect("open");

        // The `-dev` leaf only applies to a fed base (an ambient
        // `HYLLA_DATA_DIR` would win verbatim — then this assertion is inapt).
        if cfg!(debug_assertions) && dirs.root.provenance == PathProvenance::FedBase {
            assert!(dirs.root.path.as_str().ends_with("io.hylla.app-dev"));
        }
        assert!(dirs.corpus_db.path.exists(), "corpus hylla.db created");
        assert!(dirs.settings_db.path.exists(), "settings.db created");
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
