//! Hylla FE seam grafted onto the terax shell.
//!
//! Thin `#[tauri::command]` wrappers over `Arc<dyn hylla_fe_api::FeApi>` — the
//! same port `hylla-fe-api`'s axum devserver (the Playwright e2e target)
//! exposes over HTTP/SSE. Both front ends hold ONE `Arc<dyn FeApi>` built once
//! at startup over a real, on-disk libsql-backed `LibsqlStorage`; neither opens
//! a second path to `hylla_storage`.
//!
//! Each command is a one-liner over a plain `*_impl` fn taking `&HyllaState`
//! (not `tauri::State`) — `tauri::State`'s inner field has no public ctor
//! outside a live `tauri::App`, so plain-fn bodies stay unit-testable against a
//! real `FeApi` without booting Tauri. Registered from terax's `run()` via an
//! additive `.manage()` + `generate_handler!` block; terax modules untouched.

use std::sync::Arc;

use camino::Utf8PathBuf;
use hylla_config::{resolve_data_dirs, Cascade, Layer};
use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestSummary, LiveFeApi, NodeDetail,
};
use hylla_model::{ArtifactRef, NodeId, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_settings::{HarnessProfile, SettingsDb};
use hylla_storage::{GraphHead, Storage};
use hylla_storage_libsql::LibsqlStorage;
use tauri::State;

/// Tauri-managed Hylla state: one shared `Arc<dyn FeApi>` plus the open
/// `settings.db` handle, `manage()`d once at startup and injected into every
/// Hylla command via `tauri::State`.
pub struct HyllaState {
    api: Arc<dyn FeApi>,
    /// The migrated `settings.db` handle, held open for the app's lifetime so
    /// the persistent seam (harness tuples / prompt templates / workflow defs,
    /// HYLLA.md §1 persistence split) stays live. Read by the trust authority
    /// surface ([`crate::trust`]) via [`HyllaState::settings`]; more consumers
    /// (harness/workflow crates) land later.
    settings: SettingsDb,
    /// A seeded harness row captured at startup, held ONLY to supply a
    /// `time::OffsetDateTime` value for the settings commands' wire→
    /// [`HarnessProfile`] conversion ([`crate::settings_cmds`]): `time` is a
    /// transitive-only dep here so its type can't be named to construct one,
    /// and `harness_upsert` overwrites `updated_at = now()` regardless — any
    /// real value is correct. Mirrors the devserver's `harness_ts_donor`.
    harness_ts_donor: HarnessProfile,
}

impl HyllaState {
    /// Borrows the open `settings.db` handle. The trust authority surface
    /// ([`crate::trust`]) gates GDD/edit trust decisions through it; the
    /// settings commands ([`crate::settings_cmds`]) drive harness/prompt CRUD
    /// through it. Kept an accessor (not a `pub` field) so the handle stays
    /// module-owned.
    pub(crate) fn settings(&self) -> &SettingsDb {
        &self.settings
    }

    /// Borrows the startup-captured harness donor — see [`HyllaState`]'s field
    /// doc for WHY a donor row exists (the un-nameable `OffsetDateTime`).
    pub(crate) fn harness_ts_donor(&self) -> &HarnessProfile {
        &self.harness_ts_donor
    }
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

async fn graph_head_impl(state: &HyllaState, scope: Option<Scope>) -> Result<GraphHead, String> {
    state.api.graph_head(scope).await.map_err(to_wire_err)
}

/// O(1) live-growth poll marker (open node/edge counts + max open snapshot)
/// for the FE's cheap ingest-progress poll (F1) — never opens a node/edge
/// drain, unlike `hylla_graph_stats`.
#[tauri::command]
pub async fn hylla_graph_head(
    state: State<'_, HyllaState>,
    scope: Option<Scope>,
) -> Result<GraphHead, String> {
    graph_head_impl(&state, scope).await
}

async fn ingest_start_impl(
    state: &HyllaState,
    request: IngestRequest,
) -> Result<IngestSummary, String> {
    state.api.ingest_start(request).await.map_err(to_wire_err)
}

/// Runs a code-only ingest SYNCHRONOUSLY, returning its terminal
/// [`IngestSummary`] — the call resolves only once the batch `apply` has landed
/// (U7 killed the fake-async run-handle/`ingest_status` polling seam), so a
/// failure can never present as a silently-stuck run.
#[tauri::command]
pub async fn hylla_ingest_start(
    state: State<'_, HyllaState>,
    request: IngestRequest,
) -> Result<IngestSummary, String> {
    ingest_start_impl(&state, request).await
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

/// Builds the config cascade that governs on-disk path resolution: env-only
/// (`Layer::from_env`) — the `HYLLA_DATA_DIR` / `HYLLA_STORAGE__DB_PATH` escape
/// hatches HYLLA.md §1's persistence split promises. No defaults/TOML layer is
/// needed — [`resolve_data_dirs`] reads only `data_dir` + `storage.db_path`,
/// both optional (absence = fall through to the fed base / platform default).
fn build_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_env());
    cascade
}

/// PERSISTENT-SEAM entry point (SPEC §14.3 / HYLLA.md §1 persistence split):
/// builds the real, on-disk-backed [`HyllaState`] from an optional fed
/// `app_data_dir` base.
///
/// A PURE function of `app_data_dir` + process env — takes no `tauri::App`, so
/// it is unit-testable without a live Tauri runtime. Path authority lives
/// ENTIRELY in `hylla-config`: [`resolve_data_dirs`] maps the fed base (or,
/// absent it — [`init_state`]'s `None` case — the platform default keyed on
/// `hylla_config::HYLLA_APP_ID` == the `io.hylla.app` bundle identifier) to the
/// corpus `hylla.db` + `settings.db` under one root, appending a `-dev` leaf
/// suffix in debug builds so repo-cloners never collide with an installed
/// release. This shell NEVER computes paths itself.
///
/// Creates the resolved root dir before opening either db (a fresh install may
/// not have it yet), so first run is a loud create, never a silent open-fail.
async fn build_state_with(
    app_data_dir: Option<Utf8PathBuf>,
) -> Result<HyllaState, Box<dyn std::error::Error>> {
    let cascade = build_cascade();
    let dirs = resolve_data_dirs(&cascade, app_data_dir.as_deref())?;

    // Root may not exist yet; both dbs land under it. create_dir_all idempotent.
    std::fs::create_dir_all(dirs.root.path.as_std_path())?;

    let storage = LibsqlStorage::open_local(&dirs.corpus_db.path).await?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (aggregate
    // base + FTS5 + vector DDL), not `LibsqlStorage`'s inherent `ensure_schema`.
    Storage::ensure_schema(&storage).await?;
    let storage: Arc<dyn Storage> = Arc::new(storage);

    // Open + migrate `settings.db` at the same persistent root; held for life.
    let settings = SettingsDb::open(&dirs.settings_db.path).await?;
    let harness_ts_donor = seed_and_capture_donor(&settings).await?;

    let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage));
    Ok(HyllaState {
        api,
        settings,
        harness_ts_donor,
    })
}

/// Idempotently seeds the default harness profiles (SPEC §14.1 — so the FE
/// harness list is never empty on first run) and returns one row as the
/// [`HyllaState::harness_ts_donor`]. Seeding always leaves ≥3 rows, so the
/// capture never fails on a real db; an empty result is a loud error, never a
/// silent skip.
async fn seed_and_capture_donor(
    settings: &SettingsDb,
) -> Result<HarnessProfile, Box<dyn std::error::Error>> {
    settings.seed_default_harness_profiles().await?;
    settings
        .harness_list(Some(1))
        .await?
        .items
        .into_iter()
        .next()
        .ok_or_else(|| "seed_default_harness_profiles produced no rows".into())
}

/// Blocks the setup thread to build the real, on-disk [`HyllaState`] at the
/// PLATFORM-DEFAULT root (`hylla_config::HYLLA_APP_ID`) — called from terax's
/// `run()` setup, `.manage()`d alongside terax's own states.
///
/// Feeds `None` (not a Tauri `app_data_dir`) because it is `.manage()`d without
/// an `App` handle in scope; the platform default resolves to the SAME
/// `io.hylla.app` root the bundle identifier derives, so it is byte-identical to
/// a fed base for a real install.
///
/// Panics if a real libsql-backed `FeApi` can't construct at startup: the shell
/// has no meaningful degraded mode without its graph backend.
pub fn init_state() -> HyllaState {
    tauri::async_runtime::block_on(build_state_with(None))
        .expect("a real on-disk libsql-backed FeApi state must construct at startup")
}

#[cfg(test)]
mod tests {
    use hylla_config::PathProvenance;
    use hylla_model::{ArtifactRef, Snapshot};
    use hylla_storage::ArtifactMeta;

    use super::*;

    async fn state() -> (HyllaState, Arc<LibsqlStorage>) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        let storage = Arc::new(storage);
        let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage.clone()));
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let harness_ts_donor = seed_and_capture_donor(&settings).await.expect("donor");
        (
            HyllaState {
                api,
                settings,
                harness_ts_donor,
            },
            storage,
        )
    }

    /// Acceptance (a): `build_state_with(Some(base))` twice sequentially, with an
    /// on-disk write between the two, and the second open reads the first
    /// session's persisted corpus write — proving the seam is real on-disk
    /// libsql, not `open_in_memory`. The between-write goes through a direct
    /// `LibsqlStorage` handle (not the `FeApi`) because `FeApi` has no cheap
    /// non-ingest corpus write path.
    #[tokio::test]
    async fn build_state_with_persists_corpus_writes_across_sequential_reopens() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");

        // Session one: materialize the persistent db + schema on disk.
        let state1 = build_state_with(Some(base.clone())).await.expect("open 1");
        assert!(
            list_artifacts_impl(&state1)
                .await
                .expect("list 1")
                .is_empty(),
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
                        latest_version: Snapshot::new(1),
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
                    latest_version: Snapshot::new(1),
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

    /// `graph_head_impl` on an empty store reports the default (zeroed)
    /// marker, then STRICTLY advances (node_count > 0, max_snapshot grows)
    /// after a real `ingest_start_impl` write — locks the FE1 cheap-poll
    /// seam through the Tauri handler, matching
    /// `graph_head_grows_across_a_real_ingest` in `hylla-fe-api`.
    /// `upsert_artifact` alone (the prior fixture) never touches
    /// `nodes`/`edges` — `graph_head` reads ONLY those tables — so a real
    /// ingest is required to exercise growth, not just non-regression.
    #[tokio::test]
    async fn graph_head_command_advances_after_a_real_write() {
        let (state, _storage) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/graph-head-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let before = graph_head_impl(&state, Some(scope.clone()))
            .await
            .expect("graph_head_impl before");
        assert_eq!(before, GraphHead::default(), "empty store = zero marker");

        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "fn foo() -> i32 { 1 }\n").expect("write");
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        ingest_start_impl(
            &state,
            IngestRequest {
                repo,
                artifact,
                version: "0.0.1".into(),
            },
        )
        .await
        .expect("ingest_start_impl");

        let after = graph_head_impl(&state, Some(scope))
            .await
            .expect("graph_head_impl after");
        assert!(after.node_count > 0, "ingest grew the node count");
        assert!(
            after.max_snapshot > before.max_snapshot,
            "ingest strictly advanced max_snapshot"
        );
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
