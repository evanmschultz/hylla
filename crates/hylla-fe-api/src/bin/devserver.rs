//! The axum dev server: exposes [`hylla_fe_api::FeApi`] as JSON over a
//! REAL libsql [`LibsqlStorage`] core, so Playwright never talks to a
//! binding-less server backed by fixture data alone (the exact v1 Wails/
//! Astro-devserver failure `docs/RUST_REWRITE_EVALUATION.md`'s fe-postmortem
//! item calls out — `docs/MVP_BUILD_PLAN.md` U7.1).
//!
//! Binds `127.0.0.1:4952` by default (the pinned FE endpoint ruling in
//! `docs/MVP_BUILD_PLAN.md`'s "Orchestrator-provisioned local assets"
//! section), overridable via `HYLLA_FE_API_ADDR` through `hylla-config` (the
//! sole `std::env` reader in the workspace). `--seed-fixture` ingests a
//! real, small, in-repo Rust source tree (`crates/hylla-model/src`) through
//! the same code-only ingest path `FeApi::ingest_start` uses, so Playwright
//! always has real graph content to assert against rather than an empty
//! store.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use camino::Utf8PathBuf;
use hylla_config::Cascade;
use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestSummary, LiveFeApi, NodeDetail, parse_node_id,
};
use hylla_model::{ArtifactRef, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_storage::{GraphHead, Storage};
use hylla_storage_libsql::LibsqlStorage;
use serde::Deserialize;

/// Built-in default for [`resolve_addr`] — the pinned FE devserver bind
/// address (`docs/MVP_BUILD_PLAN.md`: "the `hylla-fe-api` axum devserver
/// MUST default-bind 127.0.0.1:4952").
const DEFAULT_ADDR_TOML: &str = "fe_api_addr = \"127.0.0.1:4952\"\n";

/// This binary's top-level error type: `anyhow` is not a dependency of this
/// crate (bin-edge errors here just need to print and exit non-zero), so a
/// boxed `std::error::Error` plays that role instead.
type BoxError = Box<dyn std::error::Error>;

/// Resolves the bind address: the pinned default, overridable via
/// `HYLLA_FE_API_ADDR` (routed through `hylla-config`'s cascade, never a
/// direct `std::env::var` call per the workspace's sole-env-reader rule).
fn resolve_addr() -> Result<SocketAddr, BoxError> {
    let cascade = Cascade::standard(DEFAULT_ADDR_TOML, None)?;
    let addr: String = cascade.resolve::<String>("fe_api_addr")?.value;
    Ok(addr.parse()?)
}

/// The real, small, in-repo Rust source tree `--seed-fixture` ingests —
/// `hylla-model`'s own `src/`, resolved relative to this crate's manifest
/// dir so it works regardless of the process's current working directory.
fn seed_fixture_repo() -> Utf8PathBuf {
    let manifest_dir = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .expect("crates/hylla-fe-api has a parent crates/ dir")
        .join("hylla-model")
        .join("src")
}

/// The artifact identity `--seed-fixture` ingests the fixture repo under.
fn seed_fixture_artifact() -> ArtifactRef {
    ArtifactRef::new("hylla-fixture/hylla-model", "main")
        .expect("literal artifact_id/branch are non-empty")
}

#[derive(Clone)]
struct AppState {
    api: Arc<dyn FeApi>,
}

async fn list_artifacts(
    State(state): State<AppState>,
) -> Result<Json<Vec<ArtifactSummary>>, FeError> {
    Ok(Json(state.api.list_artifacts().await?))
}

async fn graph_view(
    State(state): State<AppState>,
    Json(q): Json<GraphViewQuery>,
) -> Result<Json<GraphView>, FeError> {
    Ok(Json(state.api.graph_view(q).await?))
}

async fn search(
    State(state): State<AppState>,
    Json(q): Json<SearchQuery>,
) -> Result<Json<Page<SearchHit>>, FeError> {
    Ok(Json(state.api.search(q).await?))
}

/// Flat query params for the node-detail / graph-stats / coverage GET
/// endpoints. `artifact_id`/`branch` both absent means "corpus scope" for
/// `graph_stats` (whole-store), and is a `400` for the endpoints that
/// require a concrete artifact ([`node_detail`], [`enrichment_coverage`]).
#[derive(Debug, Deserialize)]
struct ScopeParams {
    artifact_id: Option<String>,
    branch: Option<String>,
}

impl ScopeParams {
    fn scope(&self) -> Result<Option<Scope>, FeError> {
        match (&self.artifact_id, &self.branch) {
            (None, None) => Ok(None),
            (Some(id), Some(branch)) => Ok(Some(Scope::Artifact(ArtifactRef::new(
                id.clone(),
                branch.clone(),
            )?))),
            _ => Err(FeError::InvalidInput(hylla_model::ModelError::EmptyBranch)),
        }
    }

    fn artifact(&self) -> Result<ArtifactRef, FeError> {
        let id = self.artifact_id.clone().ok_or(FeError::InvalidInput(
            hylla_model::ModelError::EmptyArtifactId,
        ))?;
        let branch = self
            .branch
            .clone()
            .ok_or(FeError::InvalidInput(hylla_model::ModelError::EmptyBranch))?;
        Ok(ArtifactRef::new(id, branch)?)
    }
}

#[derive(Debug, Deserialize)]
struct NodeDetailParams {
    #[serde(flatten)]
    scope: ScopeParams,
    id: String,
}

async fn node_detail(
    State(state): State<AppState>,
    Query(params): Query<NodeDetailParams>,
) -> Result<Json<NodeDetail>, FeError> {
    let artifact = params.scope.artifact()?;
    let node_id =
        parse_node_id(&params.id).map_err(|_| FeError::IngestRunNotFound(params.id.clone()))?;
    Ok(Json(
        state
            .api
            .node_detail(Scope::Artifact(artifact), node_id)
            .await?,
    ))
}

async fn graph_stats(
    State(state): State<AppState>,
    Query(params): Query<ScopeParams>,
) -> Result<Json<GraphStats>, FeError> {
    Ok(Json(state.api.graph_stats(params.scope()?).await?))
}

/// `GET /graph_head`: the cheap O(1) live-growth poll marker (F1). Same
/// `ScopeParams` shape as `/graph_stats` (both absent = corpus scope). The FE
/// polls this and refetches `/graph_view` only when the returned
/// [`GraphHead`] changes — catching out-of-process ingests a
/// process-lifetime status signal would miss.
async fn graph_head(
    State(state): State<AppState>,
    Query(params): Query<ScopeParams>,
) -> Result<Json<GraphHead>, FeError> {
    Ok(Json(state.api.graph_head(params.scope()?).await?))
}

async fn enrichment_coverage(
    State(state): State<AppState>,
    Query(params): Query<ScopeParams>,
) -> Result<Json<EnrichmentCoverage>, FeError> {
    Ok(Json(
        state.api.enrichment_coverage(params.artifact()?).await?,
    ))
}

/// `POST /ingest`: runs a code-only ingest synchronously and returns its
/// terminal [`IngestSummary`] in the response body (U7 ruling (b) — the
/// fake-async run-handle + SSE-poll machinery is deleted; the request holds
/// open until the batch has landed).
async fn ingest_start(
    State(state): State<AppState>,
    Json(req): Json<IngestRequest>,
) -> Result<Json<IngestSummary>, FeError> {
    Ok(Json(state.api.ingest_start(req).await?))
}

/// Ingests [`seed_fixture_repo`] under [`seed_fixture_artifact`] through the
/// same [`FeApi::ingest_start`] path a real FE-driven ingest uses, so
/// `--seed-fixture` proves the exact code path Playwright will exercise.
async fn seed_fixture(api: &dyn FeApi) -> Result<(), BoxError> {
    let repo = seed_fixture_repo();
    tracing::info!(%repo, "seeding fixture ingest");
    let summary = api
        .ingest_start(IngestRequest {
            repo,
            artifact: seed_fixture_artifact(),
            version: "0.0.1".into(),
        })
        .await?;
    tracing::info!(
        files_ingested = summary.files_ingested,
        nodes_written = summary.nodes_written,
        edges_written = summary.edges_written,
        "fixture seeded"
    );
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    tracing_subscriber::fmt::init();

    let storage = LibsqlStorage::open_in_memory().await?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (the
    // aggregate migration chaining base + FTS5 search + vector DDL), not
    // `LibsqlStorage`'s own inherent `ensure_schema` (base tables only) —
    // Rust would otherwise silently prefer the inherent method by name
    // resolution, leaving `/search` unusable against a fresh store.
    Storage::ensure_schema(&storage).await?;
    let storage: Arc<dyn Storage> = Arc::new(storage);
    let api: Arc<dyn FeApi> = Arc::new(LiveFeApi::new(storage));

    if std::env::args().any(|arg| arg == "--seed-fixture") {
        seed_fixture(api.as_ref()).await?;
    }

    let state = AppState { api };
    let app = Router::new()
        .route("/artifacts", get(list_artifacts))
        .route("/graph_view", post(graph_view))
        .route("/search", post(search))
        .route("/node", get(node_detail))
        .route("/graph_stats", get(graph_stats))
        .route("/graph_head", get(graph_head))
        .route("/enrichment_coverage", get(enrichment_coverage))
        .route("/ingest", post(ingest_start))
        .with_state(state);

    let addr = resolve_addr()?;
    tracing::info!(%addr, "hylla-fe-api devserver listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
