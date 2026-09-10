//! The axum dev server: exposes [`hylla_fe_api::FeApi`] as JSON over a
//! REAL libsql [`LibsqlStorage`] core, so Playwright never talks to a
//! binding-less server backed by fixture data alone — that shape yields a
//! silent false PASS.
//!
//! Binds `127.0.0.1:4952` by default, overridable via `HYLLA_FE_API_ADDR`
//! through `hylla-config` (the
//! sole `std::env` reader in the workspace). `--seed-fixture` ingests a
//! real, small, in-repo Rust source tree (`crates/hylla-model/src`) through
//! the same code-only ingest path `FeApi::ingest_start` uses, so Playwright
//! always has real graph content to assert against rather than an empty
//! store.
//!
//! `--db <path>` (D1) opens a persistent on-disk corpus at `path` instead of
//! the default in-memory store, mirroring the Tauri shell's
//! `build_state_from` (`app/src-tauri/src/hylla.rs`) sequence —
//! `create_dir_all` → `open_local` → `configure_embedding_dim` → fully-qualified
//! `Storage::ensure_schema` — so the corpus survives process restarts (no
//! `--db` = unchanged in-memory behavior).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use camino::Utf8PathBuf;
use hylla_config::{AlgoModelSetting, Cascade, Resolved, models};
use hylla_fe_api::{
    ArtifactSummary, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery, IngestRequest,
    IngestSummary, LiveFeApi, NodeDetail, WorkflowEvent, WorkflowEventPage, parse_node_id,
};
use hylla_ingest::ContentRuntimeError;
use hylla_model::{ArtifactRef, Page, Scope, SearchHit, SearchQuery};
use hylla_search::analytics::GraphStats;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, DEFAULT_PROFILE, EventRow, GranularityError, HarnessProfile,
    NodeTypeGranularity, OutputMode, ProfileName, PromptTemplate, SettingsDb, SettingsError,
    TrustDecision, TrustKind, model_setting_key, strip_model_setting_prefix,
};
use hylla_storage::{GraphHead, Storage};
use hylla_storage_libsql::LibsqlStorage;
use hylla_workflow::{ValidationError, WorkflowDefinition, WorkflowPersistError};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

/// Built-in default for [`resolve_addr`] — the pinned FE devserver bind
/// address (`SPEC.md` `DES-154`), overridable by `HYLLA_FE_API_ADDR`.
/// `app/src/lib/hylla/transport.ts` carries the same address as an
/// INDEPENDENTLY COMPILED TS constant with no shared source: nothing but this
/// pin makes the two agree, so changing either alone silently breaks the FE
/// against a live backend.
const DEFAULT_ADDR_TOML: &str = "fe_api_addr = \"127.0.0.1:4952\"\n";

/// The least-specific layer of this process's cascade: the pinned address plus
/// the shipped `hylla-config` definitions, disjoint keys folded into ONE
/// defaults string.
///
/// The batch definition is what lets an ingest this server serves plan a request
/// with NO declared bound — `resolve_max_batch_tokens` compiles no fallback.
/// Carried as the `Cascade::standard` defaults argument so a `--config` file and
/// the environment both outrank it by construction.
fn shipped_defaults_toml() -> String {
    format!(
        "{DEFAULT_ADDR_TOML}{}{}",
        hylla_config::WEIGHTS_DEFAULTS_TOML,
        hylla_config::EMBED_BATCH_DEFAULTS_TOML
    )
}

/// This binary's top-level error type: `anyhow` is not a dependency of this
/// crate (bin-edge errors here just need to print and exit non-zero), so a
/// boxed `std::error::Error` plays that role instead.
type BoxError = Box<dyn std::error::Error>;

/// Reads `--db <path>`'s value from the raw arg list — no `clap` dep on this
/// crate (a devserver-only concern doesn't earn a workspace dep), mirroring
/// the existing flag-scan style `main` already uses for `--seed-fixture`.
/// Absent flag = `None` = the prior in-memory default is unchanged (D1
/// acceptance (3)); `--db` with no following value is a loud CLI usage error,
/// never a silent ignore.
fn db_path_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--db" {
            let value = args
                .next()
                .ok_or("--db requires a path argument, e.g. --db /path/to/hylla.db")?;
            return Ok(Some(Utf8PathBuf::from(value)));
        }
    }
    Ok(None)
}

/// Reads `--settings-db <path>` (D2): opens a persistent `settings.db` at
/// `path` for the trust/harness/prompt HTTP shims. Absent flag = the
/// in-memory default (dropped on exit) — sufficient for Playwright, which
/// seeds every fixture it needs per test. `--settings-db` with no following
/// value is a loud CLI usage error, never a silent ignore (mirrors
/// [`db_path_arg`]).
fn settings_db_path_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--settings-db" {
            let value = args.next().ok_or(
                "--settings-db requires a path argument, e.g. --settings-db /path/to/settings.db",
            )?;
            return Ok(Some(Utf8PathBuf::from(value)));
        }
    }
    Ok(None)
}

/// Resolves the bind address from the SHARED cascade `main` builds once: the
/// pinned default, overridable via `HYLLA_FE_API_ADDR` (routed through
/// `hylla-config`, never a direct `std::env::var` call per the workspace's
/// sole-env-reader rule). Taking `&Cascade` (rather than building its own)
/// keeps the address and the corpus vector width resolving off ONE identical
/// layer stack, and makes this unit-testable against an explicit cascade.
fn resolve_addr(cascade: &Cascade) -> Result<SocketAddr, BoxError> {
    let addr: String = cascade.resolve::<String>("fe_api_addr")?.value;
    Ok(addr.parse()?)
}

/// Binds `storage` to the FE surface with the OPERATOR's rank tuning, resolved
/// off the SAME cascade as the bind address and the corpus width.
///
/// The FE leg and an MCP server over one corpus must blend on ONE declaration:
/// ranking here on compiled defaults while MCP ranks on the cascade makes a
/// retracted node (veracity 0.0) suppressed on one surface and surfaced on the
/// other. A malformed declaration is the typed `hylla-config` refusal — the
/// server never starts on defaults it silently substituted.
fn live_api(cascade: &Cascade, storage: Arc<dyn Storage>) -> Result<LiveFeApi, BoxError> {
    let w = hylla_config::resolve_weights_config(cascade)?;
    Ok(
        LiveFeApi::new(storage).with_blend_weights(hylla_search::BlendWeights {
            veracity_weight: w.veracity_weight.value,
            activation_weight: w.activation_weight.value,
            ucb_c: w.ucb_c.value,
            decay_half_life_snapshots: w.decay_half_life_snapshots.value,
            decay_floor: w.decay_floor.value,
        }),
    )
}

/// The ONE algorithm id whose configured vector width bootstraps the devserver
/// corpus index.
const EMBED_CONTENT_ALGO: &str = "embed_content";

/// Opens the devserver corpus DIMENSION-FIRST from the shared `cascade`:
/// `Some(path)` = the persistent `--db` target, `None` = the in-memory default.
///
/// The width resolves from the SAME cascade BEFORE any `create_dir_all` or db
/// open, and is configured on BOTH branches BEFORE `ensure_schema` renders the
/// `F32_BLOB(n)` DDL (DL-88/89: dim is a parameter, never a hardcoded
/// constant) — so a missing/invalid width fails loud before THIS CALL creates
/// or opens the corpus parent directory or file (state from an earlier run is
/// untouched), and an existing corpus reopened at the wrong width fails loud
/// before `node_embeddings` could be rewritten. An ABSENT width is a typed
/// REJECT ([`ContentRuntimeError::CorpusWidthUnresolved`]) at THIS resolution,
/// before any directory or file exists: a vector-less corpus has nowhere for an
/// embedding to land, so serving one is refused rather than reported and
/// continued (DL-161). The resolved width is returned so the caller mints the
/// content-embedding runtime off the SAME value the index was rendered at.
async fn open_corpus_storage(
    cascade: &Cascade,
    db_path: Option<&Utf8PathBuf>,
) -> Result<(LibsqlStorage, Resolved<NonZeroU32>), BoxError> {
    let embedding_dim = models::resolve_optional_embedding_dim(cascade, EMBED_CONTENT_ALGO)?
        .ok_or(ContentRuntimeError::CorpusWidthUnresolved)?;

    let storage = match db_path {
        Some(path) => {
            // Parent dir may not exist yet (fresh `--db` target) — create it
            // so first run is a loud create, never a silent open-fail;
            // idempotent on restart. `path` itself is the db FILE, so its
            // parent is what must exist, unlike the Tauri shell's dir-root.
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            tracing::info!(%path, "opening persistent corpus");
            LibsqlStorage::open_local(path.as_std_path()).await?
        }
        None => LibsqlStorage::open_in_memory().await?,
    };
    storage.configure_embedding_dim(embedding_dim.value)?;
    // Fully-qualified so this resolves to `Storage::ensure_schema` (the
    // aggregate migration chaining base + FTS5 search + vector DDL), not
    // `LibsqlStorage`'s own inherent `ensure_schema` (base tables only) —
    // Rust would otherwise silently prefer the inherent method by name
    // resolution, leaving `/search` unusable against a fresh store. Its DDL
    // is `IF NOT EXISTS`-idempotent, so re-running it against a restarted
    // `--db` file is safe and does not re-ingest or wipe existing rows.
    Storage::ensure_schema(&storage).await?;
    Ok((storage, embedding_dim))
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
    /// The `settings.db` handle backing the D2 trust/harness/prompt shims
    /// (`SettingsDb` is a cheap `Arc`-backed clone; the extra `Arc` keeps
    /// `AppState: Clone` uniform and lets handlers borrow it freely).
    settings: Arc<SettingsDb>,
    /// A donor harness row supplying an `OffsetDateTime` value for the
    /// wire→[`HarnessProfile`] conversion: `time::OffsetDateTime` is only a
    /// TRANSITIVE dep here so its type cannot be named in this crate, yet the
    /// struct field must be initialized. `harness_upsert` overwrites
    /// `updated_at` with `now()` regardless, so any real value is correct —
    /// captured once from the seeded defaults at startup (always ≥1 row).
    harness_ts_donor: Arc<HarnessProfile>,
    /// Serializes ALL write handlers (ENV-2 fix, DL-27). Both backing stores —
    /// the corpus `LibsqlStorage` and the `settings.db` `SettingsDb` — each
    /// hold ONE `libsql::Connection` (`lib.rs:292`), and a single connection
    /// forbids concurrent `BEGIN IMMEDIATE` (`apply.rs:102`): two writers
    /// racing on the shared conn surfaced the intermittent 500 "cannot start a
    /// transaction within a transaction" under concurrent poll+ingest. ONE
    /// mutex conservatively serializes every writer (`/ingest`, `/trust_set`,
    /// `/harness` POST/DELETE, `/prompt` POST/DELETE) — slightly over-broad
    /// (the two conns are independent) but minimal-correct and ample for a
    /// dev bin; reads stay fully concurrent (plain SELECTs open no txn, so
    /// read+write never trips the guard).
    write_lock: Arc<Mutex<()>>,
}

/// Loopback dev spellings allowed with NO declaration, so the Playwright tier
/// (`baseURL` = the first) passes with zero operator action.
const DEFAULT_ALLOWED_ORIGINS: [&str; 2] = ["http://localhost:1420", "http://127.0.0.1:1420"];

/// The undeclared allowed set.
fn default_allowed_origins() -> Vec<String> {
    DEFAULT_ALLOWED_ORIGINS
        .iter()
        .map(|o| (*o).to_string())
        .collect()
}

/// Reads repeatable `--allow-origin <origin>`, each ADDING to
/// [`default_allowed_origins`] — a declaration widens, never replaces, so
/// declaring one keeps the loopback tier working. Raw-arg scan like
/// [`db_path_arg`] (no `clap` dep, and `std::env::var` is denied outside
/// `hylla-config`). A flag with no value is a loud usage error.
///
/// Declared rather than compiled because `app/vite.config.ts` binds the dev
/// server to `TAURI_DEV_HOST`: with that set the page origin is NEITHER loopback
/// spelling, and a fixed set would refuse the whole app.
fn allow_origin_args() -> Result<Vec<String>, BoxError> {
    let mut allowed = default_allowed_origins();
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--allow-origin" {
            allowed.push(args.next().ok_or(
                "--allow-origin requires an origin argument, e.g. --allow-origin http://10.0.0.2:1420",
            )?);
        }
    }
    Ok(allowed)
}

/// The whole CORS verdict: refuse iff the method is outside the safe list AND an
/// `Origin` is PRESENT AND its value is not allowed.
///
/// TAKES NO PATH. A path-keyed rule leaves the POST-verb reads and every route
/// added later ungated; ranging over the method covers them by construction.
/// A safe LIST, not a deny list: an unlisted method (`any()` routes, extension
/// verbs) is refused rather than waved through. A present value that cannot be
/// read as a string is refused, never treated as absent — an
/// undecomposable-means-allowed reading admits `Origin: null`, which is what a
/// downgraded referrer policy sends.
fn cors_refused(method: &Method, origin: Option<&HeaderValue>, allowed: &[String]) -> bool {
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    match origin {
        None => false,
        Some(value) => match value.to_str() {
            Ok(text) => !allowed.iter().any(|a| a == text),
            Err(_) => true,
        },
    }
}

/// Refusal text naming the expected origins, so a moved page origin is
/// self-diagnosing rather than an opaque 403.
fn cors_refusal_body(allowed: &[String]) -> String {
    format!(
        "403 cors: a mutating request from this Origin is refused.\nallowed origins: {}\nadd one with --allow-origin <origin>\n",
        allowed.join(", ")
    )
}

/// Dev-only CORS. Reads stay WIDE — the ergonomic reason this bin exists — while
/// a MUTATING method carrying a foreign `Origin` is refused 403 BEFORE the router
/// runs, so no handler sees it. `127.0.0.1:4952` is reachable from any page open
/// in the developer's own browser, and `/trust_set` on this router is the gate
/// deciding what an editing agent may touch.
///
/// Server-side refusal rather than a header stamp: a `no-cors` simple POST with
/// `content-type: text/plain` skips preflight entirely, so header policy alone
/// stops nothing. `OPTIONS` still short-circuits to `204` before routing, and an
/// allowed origin is echoed EXACTLY rather than `*` so a credentialed preflight
/// stays valid.
async fn dev_cors(State(allowed): State<Arc<Vec<String>>>, req: Request, next: Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).cloned();
    if cors_refused(req.method(), origin.as_ref(), &allowed) {
        return (StatusCode::FORBIDDEN, cors_refusal_body(&allowed)).into_response();
    }
    let echo = origin.filter(|v| {
        v.to_str()
            .is_ok_and(|text| allowed.iter().any(|a| a == text))
    });

    let is_preflight = req.method() == Method::OPTIONS;
    let mut resp = if is_preflight {
        StatusCode::NO_CONTENT.into_response()
    } else {
        next.run(req).await
    };
    let h = resp.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        echo.unwrap_or(HeaderValue::from_static("*")),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
    );
    // Wildcard rather than a fixed `content-type`: this dev bin's posture is
    // deliberately permissive (matches the `*`-origin above), so any header a
    // future FE sends (auth/custom) is allowed without a silent preflight
    // block. Safe here because ACAO is `*` (never credentialed), where `*`
    // Allow-Headers is honored; NOT a production posture (dev bin only).
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("*"),
    );
    resp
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

/// Flat query params for `GET /workflow_events`. All optional: absent `after`
/// (or `"0"`) = full replay, absent `run_id` = every run, absent `limit` =
/// fully drained (truncation impossible). `run_id` is snake_case on the wire
/// (matches `EventRow::run_id`).
#[derive(Debug, Deserialize)]
struct WorkflowEventsParams {
    after: Option<String>,
    run_id: Option<String>,
    limit: Option<usize>,
}

/// [`EventRow`] → serde-pure [`WorkflowEvent`]. Lives HERE (bin), never in the
/// `hylla-fe-api` lib, so the contract crate keeps no `hylla-settings` dep
/// (DTO-purity, K1). `payload` is moved as a first-class JSON value — no
/// re-encode, so it round-trips byte-exact.
fn event_row_to_wire(row: EventRow) -> WorkflowEvent {
    WorkflowEvent {
        id: row.id,
        ts_ms: row.ts_ms,
        scope: row.scope,
        run_id: row.run_id,
        workflow: row.workflow,
        step_key: row.step_key,
        name: row.name,
        payload: row.payload,
    }
}

/// Core of `GET /workflow_events`: drains `events_after` and maps rows to the
/// wire shape. Factored out of the axum handler so the co-located test can
/// exercise it against a real in-memory `SettingsDb` without constructing a
/// full `AppState`. `truncated` propagates the storage no-silent-cap signal
/// LOUD.
async fn fetch_workflow_events(
    settings: &SettingsDb,
    after: Option<&str>,
    run_id: Option<&str>,
    limit: Option<usize>,
) -> Result<WorkflowEventPage, SettingsError> {
    let listing = settings.events_after(after, run_id, limit).await?;
    Ok(WorkflowEventPage {
        items: listing.items.into_iter().map(event_row_to_wire).collect(),
        truncated: listing.truncated,
    })
}

/// `GET /workflow_events?after=&run_id=&limit=`: the append-only workflow event
/// log as a cursor-paged JSON stream (event_log.rs:90). The FE replays with
/// `after="0"` then polls with the last-seen `id`; `run_id` isolates one run's
/// stream; `limit` reports `truncated` loud (never a silent cap).
async fn workflow_events(
    State(state): State<AppState>,
    Query(params): Query<WorkflowEventsParams>,
) -> Result<Json<WorkflowEventPage>, SettingsHttpError> {
    let page = fetch_workflow_events(
        &state.settings,
        params.after.as_deref(),
        params.run_id.as_deref(),
        params.limit,
    )
    .await?;
    Ok(Json(page))
}

/// `POST /ingest`: runs a code-only ingest synchronously and returns its
/// terminal [`IngestSummary`] in the response body (U7 ruling (b) — the
/// fake-async run-handle + SSE-poll machinery is deleted; the request holds
/// open until the batch has landed).
async fn ingest_start(
    State(state): State<AppState>,
    Json(req): Json<IngestRequest>,
) -> Result<Json<IngestSummary>, FeError> {
    // ENV-2: hold the write-lock for the whole ingest apply so a concurrent
    // writer cannot open a second `BEGIN IMMEDIATE` on the shared corpus conn.
    let _write = state.write_lock.lock().await;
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
    // Not `?`: `Termination` renders a returned `Err` with `Debug`, which prints
    // the variant name and hides the refusal the operator has to act on.
    if let Err(e) = hylla_fe_api::init_logging(hylla_fe_api::LogBridge::Capture) {
        eprintln!("{e}");
        std::process::exit(1);
    }

    // ONE cascade for the whole process: the bind address AND the corpus vector
    // width resolve off the identical layer stack, so two independently-built
    // cascades can never disagree after a mid-run env change. Built FIRST, so
    // an invalid `fe_api_addr` now fails before any storage is opened.
    let cascade = Cascade::standard(&shipped_defaults_toml(), None)?;
    let addr = resolve_addr(&cascade)?;

    // `--db <path>` (D1): a persistent on-disk corpus surviving restarts,
    // mirroring `app/src-tauri/src/hylla.rs`'s `build_state_from`. No flag =
    // the prior in-memory default (dropped on process exit), unchanged for
    // existing callers/CI. Dimension-first on both branches.
    let (storage, corpus_dim) = open_corpus_storage(&cascade, db_path_arg()?.as_ref()).await?;
    // Same cascade, same width the index was rendered at: an ingest this server
    // serves reaches a declared embedder or the process never starts.
    let content_embedding = hylla_ingest::resolve_content_embedding_runtime(&cascade, &corpus_dim)?;
    let storage: Arc<dyn Storage> = Arc::new(storage);
    let api: Arc<dyn FeApi> =
        Arc::new(live_api(&cascade, storage)?.with_content_embedding(Ok(content_embedding)));

    if std::env::args().any(|arg| arg == "--seed-fixture") {
        seed_fixture(api.as_ref()).await?;
    }

    // `settings.db` for the D2 trust/harness/prompt shims. `--settings-db` =
    // persistent file, else in-memory (Playwright seeds its own fixtures).
    // Default harness profiles are seeded idempotently so the FE harness list
    // is never empty (acceptance (3)).
    let settings = match settings_db_path_arg()? {
        Some(path) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            tracing::info!(%path, "opening persistent settings.db");
            SettingsDb::open(&path).await?
        }
        None => SettingsDb::open_in_memory().await?,
    };
    settings.seed_default_harness_profiles().await?;
    // Capture the un-nameable `OffsetDateTime` donor (see `AppState`); seeding
    // guarantees ≥1 row, so an empty list is a loud invariant break.
    let harness_ts_donor = settings
        .harness_list(Some(1))
        .await?
        .items
        .into_iter()
        .next()
        .ok_or("seed_default_harness_profiles produced no rows")?;

    let state = AppState {
        api,
        settings: Arc::new(settings),
        harness_ts_donor: Arc::new(harness_ts_donor),
        write_lock: Arc::new(Mutex::new(())),
    };
    let app = Router::new()
        .route("/artifacts", get(list_artifacts))
        .route("/graph_view", post(graph_view))
        .route("/search", post(search))
        .route("/node", get(node_detail))
        .route("/graph_stats", get(graph_stats))
        .route("/graph_head", get(graph_head))
        .route("/enrichment_coverage", get(enrichment_coverage))
        .route("/ingest", post(ingest_start))
        .route("/trust_check", post(trust_check))
        .route("/trust_set", post(trust_set))
        .route("/trust_list", get(trust_list))
        .route(
            "/harness",
            get(harness_list)
                .post(harness_upsert)
                .delete(harness_delete),
        )
        .route(
            "/prompt",
            get(prompt_list).post(prompt_upsert).delete(prompt_delete),
        )
        .route("/prompt_template", get(prompt_get))
        .route("/granularity", get(granularity_get).post(granularity_set))
        .route(
            "/model_settings",
            get(model_settings_list)
                .post(model_settings_upsert)
                .delete(model_settings_delete),
        )
        .route(
            "/routes",
            get(routes_list).post(routes_set).delete(routes_delete),
        )
        .route("/workflow", get(workflow_list).post(workflow_upsert))
        .route("/workflow_def", get(workflow_get))
        .route("/workflow_events", get(workflow_events))
        .with_state(state)
        // TERMINAL call, and the state binding precedes it deliberately: a layer
        // covers only what was registered before it, so anything chained after
        // this line would escape the gate.
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(allow_origin_args()?),
            dev_cors,
        ));

    tracing::info!(%addr, "hylla-fe-api devserver listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// D2 — trust / harness / prompt HTTP shims.
//
// Browser-context Playwright cannot call Tauri `invoke`; these thin JSON
// endpoints expose `hylla-settings`' typed CRUD over HTTP so the FE trust
// popup + settings screens are testable in a plain browser. `TrustKind` /
// `TrustDecision` / `OutputMode` / `ApiAuthMode` carry NO serde derives, so
// the wire uses lowercase string tokens mapped here; an unknown token is a
// LOUD 400 typed body, never a silent coercion (esp. `unknown` never persists
// as a trust decision).
// ---------------------------------------------------------------------------

/// Error surface for the settings shims. `bin/devserver.rs` compiles as its
/// own crate, so the orphan rule forbids `impl IntoResponse for SettingsError`
/// here — this LOCAL type carries that impl. `Bad` = a malformed wire token
/// (unknown kind/decision/output_mode/auth_mode) → 400; `NotFound` = a
/// well-formed request whose target row is absent → 404 (never conflated with
/// `Bad`); `Conflict` = a create-only collision → 409. That variant is ONE of
/// FOUR 409 sources here; the other three arrive typed from `hylla-settings` —
/// `TrustReserveLost` (a reserve CAS a rival won), `TrustReleaseNotHeld` (a
/// release the refcount floor refuses, not a CAS) and `ProfileInUse` — so a 409
/// body is not evidence of a collision. All distinct from a 500.
#[derive(Debug)]
enum SettingsHttpError {
    /// Caller-supplied wire token outside the known set OR a malformed request
    /// body → 400 typed body.
    Bad(String),
    /// Well-formed DELETE against an absent row (harness name / prompt key) → 404;
    /// keeps "not found" out of the malformed-`Bad` bucket per REST semantics.
    NotFound(String),
    /// A valid create-only request targeted an existing row → 409 typed body.
    Conflict(String),
    /// A typed `hylla-settings` failure; status derived per-variant.
    Settings(SettingsError),
}

impl From<SettingsError> for SettingsHttpError {
    fn from(e: SettingsError) -> Self {
        SettingsHttpError::Settings(e)
    }
}

impl IntoResponse for SettingsHttpError {
    fn into_response(self) -> Response {
        // Branch on the typed variant (never string-match): the fail-loud
        // input rejections map to 4xx; a prompt miss is 404; corruption /
        // backend / schema failures are 500; an exhausted contention budget is
        // 503, the one class that tells the client to retry.
        let (status, msg) = match self {
            SettingsHttpError::Bad(m) => (StatusCode::BAD_REQUEST, m),
            SettingsHttpError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            SettingsHttpError::Conflict(m) => (StatusCode::CONFLICT, m),
            SettingsHttpError::Settings(e) => {
                let status = match &e {
                    SettingsError::RelativeTrustPath { .. }
                    | SettingsError::UnknownTrustDecision { .. }
                    | SettingsError::TrustPathTooBroad { .. }
                    | SettingsError::InvalidTimeout { .. }
                    // Client sent a profile carrying resolved env VALUES, which
                    // Hylla refuses to persist by design (HYLLA.md §12) → bad
                    // input, not a server fault. `e.to_string()` below renders
                    // only the prefix + NAMES the variant carries; no env VALUE
                    // exists in the error, so none can reach the body or a log.
                    | SettingsError::EnvValuesNotPersistable { .. }
                    // Declared api_key_env_var is not a canonical variable NAME
                    // → rejected caller input. Neither this variant nor its
                    // ConfigError source carries the rejected string, which may
                    // itself be a pasted credential, so `e.to_string()` cannot
                    // echo it into the body or a log.
                    | SettingsError::InvalidApiKeyEnvVar { .. }
                    // Client sent an agent_type that cannot serve as a lookup
                    // key → rejected caller input. The variant carries a
                    // `&'static str` rule name and never the offending string,
                    // so `e.to_string()` echoes nothing the client supplied.
                    | SettingsError::InvalidRouteKey { .. }
                    // A declared upstream env NAME is not a variable name → the
                    // caller's own declaration is malformed and only the caller
                    // can correct it, so it belongs with the sibling 400s and
                    // not with the 500 group, which blames the server. The
                    // variant and its ConfigError source render the column, the
                    // position and the rule only — the rejected element may BE
                    // the pasted secret, so `e.to_string()` cannot echo it.
                    | SettingsError::InvalidRouteEnvName { .. } => StatusCode::BAD_REQUEST,
                    SettingsError::PromptNotFound { .. }
                    | SettingsError::LspNotRegistered { .. } => StatusCode::NOT_FOUND,
                    // This group's criterion: a well-formed request the CURRENT
                    // resource state refuses — distinct from a malformed 400 or
                    // an absent-row 404. RFC 9110 15.5.10 says a conflict MIGHT
                    // be resolvable, and the members differ in whether it is.
                    //
                    // Refcounted trust-reserve CAS races (F2): a rival artifact
                    // already pinned the root, or the trusted row vanished in the
                    // gate->reserve window.
                    SettingsError::TrustReserveLost { .. }
                    // A release found no reservation to consume. It is raised at
                    // whichever caller's release comes up empty, which may be the
                    // buggy double-releaser, an honest co-holder whose ref a buggy
                    // peer already consumed (the refcount carries no holder
                    // identity — `trust.rs` `trust_release_write`), or a caller
                    // racing `trust_revoke`. No state a caller can reach restores
                    // a consumed ref, so it REPORTS what it observed and never
                    // retries.
                    | SettingsError::TrustReleaseNotHeld { .. }
                    // The delete named an existing profile in a valid request;
                    // what refuses it is the agent_routes rows that still name it.
                    // The caller clears it by re-pointing those routes at another
                    // profile or retiring them outright (`DELETE /routes`), then
                    // resubmits the same request.
                    // The variant carries the referencing keys only, so
                    // `e.to_string()` echoes no other declared column.
                    | SettingsError::ProfileInUse { .. } => StatusCode::CONFLICT,
                    SettingsError::UnsupportedSchemaVersion { .. }
                    | SettingsError::CorruptRow(_)
                    | SettingsError::Backend(_)
                    | SettingsError::Json(_)
                    // Storage could not guarantee secure deletion — a backend
                    // condition the caller's request cannot cause or correct.
                    | SettingsError::SecureDeleteUnavailable { .. }
                    // Storage could not enforce referential integrity — same
                    // class: a backend condition no request can cause or fix.
                    | SettingsError::ForeignKeysUnavailable { .. }
                    // A migration refused a pre-existing on-disk row. No live
                    // request supplied it, so a 4xx would blame the wrong actor
                    // and the operator — not the client — must repair the row.
                    // Neither this variant nor its ConfigError source carries
                    // the rejected string, which may itself be a pasted
                    // credential, so `e.to_string()` cannot echo it.
                    | SettingsError::StoredApiKeyEnvVarInvalid { .. } => {
                        StatusCode::INTERNAL_SERVER_ERROR
                    }
                    // Exhausted contention budget -> 503 (RFC 9110 15.6.4):
                    // the delete's race budget, or a write statement that met
                    // a rival connection's lock on every retry.
                    SettingsError::DeleteRaceExhausted { .. }
                    | SettingsError::LockRetryExhausted { .. } => {
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                };
                (status, e.to_string())
            }
        };
        let mut response = (status, Json(serde_json::json!({ "error": msg }))).into_response();
        if status == StatusCode::SERVICE_UNAVAILABLE {
            // Retry-After: 1 because delay-seconds must be a nonzero integer to
            // name a delay (RFC 9110 10.2.3).
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        }
        response
    }
}

/// Uniform JSON body extractor: wraps [`axum::Json`] so a deserialize/reject
/// failure (missing required field, bad type, absent `content-type`) surfaces
/// as the SAME `{"error":...}` typed 400 body the rest of the shim returns —
/// NOT axum's default plaintext 422. Keeps every 4xx on these routes uniform
/// so the FE asserts one error shape (AC4 "typed body" intent).
struct WireJson<T>(T);

impl<T, S> FromRequest<S> for WireJson<T>
where
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = SettingsHttpError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let Json(value) = Json::<T>::from_request(req, state)
            .await
            .map_err(|e| SettingsHttpError::Bad(format!("malformed request body: {e}")))?;
        Ok(WireJson(value))
    }
}

/// Wire token → [`TrustKind`]; unknown = loud 400.
fn parse_trust_kind(s: &str) -> Result<TrustKind, SettingsHttpError> {
    match s {
        "dir" => Ok(TrustKind::Dir),
        "repo" => Ok(TrustKind::Repo),
        other => Err(SettingsHttpError::Bad(format!(
            "unknown trust kind {other:?} (want \"dir\" or \"repo\")"
        ))),
    }
}

/// [`TrustKind`] → wire token.
fn trust_kind_str(k: TrustKind) -> &'static str {
    match k {
        TrustKind::Dir => "dir",
        TrustKind::Repo => "repo",
    }
}

/// Wire token → STORABLE [`TrustDecision`]; `unknown` (and any other token) is
/// a loud 400 — `Unknown` is the absence of a decision and can never be set.
fn parse_trust_decision(s: &str) -> Result<TrustDecision, SettingsHttpError> {
    match s {
        "trusted" => Ok(TrustDecision::Trusted),
        "denied" => Ok(TrustDecision::Denied),
        other => Err(SettingsHttpError::Bad(format!(
            "unknown trust decision {other:?} (want \"trusted\" or \"denied\")"
        ))),
    }
}

/// [`TrustDecision`] → wire token (`unknown` reported on a `trust_check` miss,
/// never coerced to `trusted`).
fn trust_decision_str(d: TrustDecision) -> &'static str {
    match d {
        TrustDecision::Trusted => "trusted",
        TrustDecision::Denied => "denied",
        TrustDecision::Unknown => "unknown",
    }
}

/// Wire token → [`OutputMode`]; unknown = loud 400.
fn parse_output_mode(s: &str) -> Result<OutputMode, SettingsHttpError> {
    match s {
        "json" => Ok(OutputMode::Json),
        "jsonl" => Ok(OutputMode::Jsonl),
        "text" => Ok(OutputMode::Text),
        other => Err(SettingsHttpError::Bad(format!(
            "unknown output_mode {other:?} (want \"json\", \"jsonl\", or \"text\")"
        ))),
    }
}

/// [`OutputMode`] → wire token.
fn output_mode_str(m: OutputMode) -> &'static str {
    match m {
        OutputMode::Json => "json",
        OutputMode::Jsonl => "jsonl",
        OutputMode::Text => "text",
    }
}

/// Wire token → [`ApiAuthMode`]; unknown = loud 400.
fn parse_auth_mode(s: &str) -> Result<ApiAuthMode, SettingsHttpError> {
    match s {
        "subscription" => Ok(ApiAuthMode::Subscription),
        "api_key" => Ok(ApiAuthMode::ApiKey),
        other => Err(SettingsHttpError::Bad(format!(
            "unknown api_auth_mode {other:?} (want \"subscription\" or \"api_key\")"
        ))),
    }
}

/// [`ApiAuthMode`] → wire token.
fn auth_mode_str(m: ApiAuthMode) -> &'static str {
    match m {
        ApiAuthMode::Subscription => "subscription",
        ApiAuthMode::ApiKey => "api_key",
    }
}

/// `{ "path": "/abs/path" }` for `POST /trust_check`.
#[derive(Deserialize)]
struct TrustCheckReq {
    path: String,
}

/// `{ "decision": "trusted|denied|unknown" }` — the shared trust response.
#[derive(Serialize)]
struct TrustDecisionResp {
    decision: String,
}

/// `POST /trust_check`: resolves the effective decision for a path; a miss is
/// reported `unknown`, never coerced (SPEC trust-gate invariant).
async fn trust_check(
    State(state): State<AppState>,
    WireJson(req): WireJson<TrustCheckReq>,
) -> Result<Json<TrustDecisionResp>, SettingsHttpError> {
    let decision = state.settings.trust_check(req.path.as_str()).await?;
    Ok(Json(TrustDecisionResp {
        decision: trust_decision_str(decision).into(),
    }))
}

/// `{ "path", "kind": "dir|repo", "decision": "trusted|denied" }` for
/// `POST /trust_set`.
#[derive(Deserialize)]
struct TrustSetReq {
    path: String,
    kind: String,
    decision: String,
}

/// `POST /trust_set`: records a trust decision; echoes the stored decision.
/// Malformed `kind`/`decision` = 400 before any write.
async fn trust_set(
    State(state): State<AppState>,
    WireJson(req): WireJson<TrustSetReq>,
) -> Result<Json<TrustDecisionResp>, SettingsHttpError> {
    let kind = parse_trust_kind(&req.kind)?;
    let decision = parse_trust_decision(&req.decision)?;
    // ENV-2: serialize settings.db writers (parse/validate 400s stay lock-free).
    let _write = state.write_lock.lock().await;
    state
        .settings
        .trust_set(req.path.as_str(), kind, decision)
        .await?;
    Ok(Json(TrustDecisionResp {
        decision: trust_decision_str(decision).into(),
    }))
}

/// One `GET /trust_list` row; `decided_at` = Unix seconds (avoids naming the
/// transitive-only `time::OffsetDateTime` on the wire).
#[derive(Serialize)]
struct TrustRow {
    path: String,
    kind: String,
    decision: String,
    decided_at: i64,
}

/// `GET /trust_list`: fully drained (trust sets are small; no silent cap).
async fn trust_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<TrustRow>>, SettingsHttpError> {
    let listing = state.settings.trust_list(None).await?;
    let rows = listing
        .items
        .into_iter()
        .map(|t| TrustRow {
            path: t.path.into_string(),
            kind: trust_kind_str(t.kind).into(),
            decision: trust_decision_str(t.decision).into(),
            decided_at: t.decided_at.unix_timestamp(),
        })
        .collect();
    Ok(Json(rows))
}

/// The full harness tuple on the wire (schema v11). Enum fields
/// are lowercase string tokens; `updated_at` (Unix seconds) is OUTPUT-only —
/// `harness_upsert` restamps it, so an inbound value is ignored.
///
/// `argv` crosses the wire as a JSON ARRAY and is NEVER joined/split — a
/// string round-trip would shell-split any element containing a space, which
/// `hylla-harness/src/profile.rs` forbids (DL-168).
#[derive(Serialize, Deserialize)]
struct HarnessWire {
    name: String,
    #[serde(default)]
    argv: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    cwd: Option<String>,
    config_dir: String,
    #[serde(default)]
    mcp_seed: Option<serde_json::Value>,
    output_mode: String,
    timeout_ms: u64,
    api_auth_mode: String,
    #[serde(default)]
    api_key_env_var: Option<String>,
    #[serde(default)]
    api_base_url: Option<String>,
    #[serde(default)]
    updated_at: i64,
}

impl HarnessWire {
    /// [`HarnessProfile`] → wire (all fields; enums stringified).
    fn from_profile(p: HarnessProfile) -> Self {
        HarnessWire {
            name: p.name,
            argv: p.argv,
            env: p.env,
            cwd: p.cwd.map(|c| c.into_string()),
            config_dir: p.config_dir.into_string(),
            mcp_seed: p.mcp_seed,
            output_mode: output_mode_str(p.output_mode).into(),
            timeout_ms: p.timeout_ms,
            api_auth_mode: auth_mode_str(p.api_auth_mode).into(),
            api_key_env_var: p.api_key_env_var,
            api_base_url: p.api_base_url,
            updated_at: p.updated_at.unix_timestamp(),
        }
    }

    /// Wire → [`HarnessProfile`]. `updated_at` is copied from the
    /// startup-captured `donor` (its type is un-nameable here; `harness_upsert`
    /// overwrites it anyway). Unknown enum tokens fail loud as 400.
    fn into_profile(self, donor: &HarnessProfile) -> Result<HarnessProfile, SettingsHttpError> {
        Ok(HarnessProfile {
            name: self.name,
            argv: self.argv,
            env: self.env,
            cwd: self.cwd.map(Utf8PathBuf::from),
            config_dir: Utf8PathBuf::from(self.config_dir),
            mcp_seed: self.mcp_seed,
            output_mode: parse_output_mode(&self.output_mode)?,
            timeout_ms: self.timeout_ms,
            api_auth_mode: parse_auth_mode(&self.api_auth_mode)?,
            api_key_env_var: self.api_key_env_var,
            api_base_url: self.api_base_url,
            updated_at: donor.updated_at,
        })
    }
}

/// `GET /harness`: all profiles, fully drained.
async fn harness_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<HarnessWire>>, SettingsHttpError> {
    let listing = state.settings.harness_list(None).await?;
    Ok(Json(
        listing
            .items
            .into_iter()
            .map(HarnessWire::from_profile)
            .collect(),
    ))
}

/// `POST /harness`: upserts a profile (zero `timeout_ms`/unknown enum = 400).
async fn harness_upsert(
    State(state): State<AppState>,
    WireJson(wire): WireJson<HarnessWire>,
) -> Result<StatusCode, SettingsHttpError> {
    let profile = wire.into_profile(&state.harness_ts_donor)?;
    // ENV-2: serialize settings.db writers (wire-parse 400s stay lock-free).
    let _write = state.write_lock.lock().await;
    state.settings.harness_upsert(&profile).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?name=<n>` for `DELETE /harness`. Key is the v11 profile identity `name`;
/// the pre-v11 `prefix` key is a CLEAN BREAK, no alias (D2β-4).
#[derive(Deserialize)]
struct NameParam {
    name: String,
}

/// `DELETE /harness?name=<n>`: 204 if removed, 404 if the name was absent, 409
/// if an `agent_routes` row still names it.
async fn harness_delete(
    State(state): State<AppState>,
    Query(q): Query<NameParam>,
) -> Result<StatusCode, SettingsHttpError> {
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    if state.settings.harness_delete(&q.name).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no harness profile for name {:?}",
            q.name
        )))
    }
}

/// `?agent_type=<k>` for `DELETE /routes`. The key is the `agent_routes`
/// identity `agent_type`.
#[derive(Deserialize)]
struct RouteKeyParam {
    agent_type: String,
}

/// `DELETE /routes?agent_type=<k>`: 204 if the route went, 404 if the key named
/// none, 400 on a key that could never have been written (`InvalidRouteKey`),
/// 503 on an exhausted write-lock budget.
///
/// This is the door the `DELETE /harness` 409 asks the caller to walk through.
/// Without it the only way past a route reference is re-pointing the route at
/// some other existing profile, which forces a fiction on a caller who wants
/// the routing retired outright.
async fn routes_delete(
    State(state): State<AppState>,
    Query(q): Query<RouteKeyParam>,
) -> Result<StatusCode, SettingsHttpError> {
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    if state.settings.routes_delete(&q.agent_type).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no agent route for agent_type {:?}",
            q.agent_type
        )))
    }
}

/// One template on the wire (`GET /prompt`, `GET /prompt_template`);
/// `updated_at` = Unix seconds.
#[derive(Serialize)]
struct PromptRow {
    prompt_group: String,
    node_type: String,
    action: String,
    template: String,
    updated_at: i64,
}

impl From<PromptTemplate> for PromptRow {
    /// The group travels as its own field rather than being folded into the
    /// key: a client that cannot see which registry a row came from cannot
    /// edit it back into the same one.
    fn from(p: PromptTemplate) -> Self {
        PromptRow {
            prompt_group: p.prompt_group.as_str().to_owned(),
            node_type: p.node_type,
            action: p.action,
            template: p.template,
            updated_at: p.updated_at.unix_timestamp(),
        }
    }
}

/// Wire group → the key a single-row repo call uses.
///
/// Absent = [`DEFAULT_PROFILE`], which is what "the caller named no group"
/// means, exactly as an absent temporal pin means HEAD. A PRESENT but unusable
/// name is a loud 400: coercing it to the default would silently serve another
/// group's bodies, which the registry exists to prevent.
fn wire_group(raw: Option<&str>) -> Result<ProfileName, SettingsHttpError> {
    match raw {
        Some(s) => ProfileName::parse(s).map_err(|e| SettingsHttpError::Bad(e.to_string())),
        None => Ok(DEFAULT_PROFILE.clone()),
    }
}

/// `?prompt_group=` for `GET /prompt`.
#[derive(Deserialize)]
struct PromptListParams {
    #[serde(default)]
    prompt_group: Option<String>,
}

/// `GET /prompt[?prompt_group=]`: templates in ONE group, or — with no
/// `prompt_group` — every group, which is what an editor enumerating the whole
/// registry needs. Fully drained, so there is no cap to report.
async fn prompt_list(
    State(state): State<AppState>,
    Query(q): Query<PromptListParams>,
) -> Result<Json<Vec<PromptRow>>, SettingsHttpError> {
    let group = match q.prompt_group.as_deref() {
        Some(s) => Some(ProfileName::parse(s).map_err(|e| SettingsHttpError::Bad(e.to_string()))?),
        None => None,
    };
    let listing = state.settings.prompt_list(group.as_ref(), None).await?;
    let rows = listing.items.into_iter().map(PromptRow::from).collect();
    Ok(Json(rows))
}

/// `?prompt_group=&node_type=&action=` for `GET /prompt_template`.
#[derive(Deserialize)]
struct PromptGetParams {
    #[serde(default)]
    prompt_group: Option<String>,
    node_type: String,
    action: String,
}

/// `GET /prompt_template?[prompt_group=&]node_type=&action=`: ONE template.
///
/// Distinct from the `/prompt` list because a miss must be ANSWERABLE. An empty
/// list is a successful response, so a list surface cannot tell a client that
/// the group it named holds no such template; only a single-row read can carry
/// the fail-loud [`SettingsError::PromptNotFound`] (404, naming the group). The
/// registry has no generic fallback, so serving another group's body here would
/// hide exactly the misconfiguration the caller needs to see.
async fn prompt_get(
    State(state): State<AppState>,
    Query(q): Query<PromptGetParams>,
) -> Result<Json<PromptRow>, SettingsHttpError> {
    let group = wire_group(q.prompt_group.as_deref())?;
    let found = state
        .settings
        .prompt_get(&group, &q.node_type, &q.action)
        .await?;
    Ok(Json(PromptRow::from(found)))
}

/// `{ "prompt_group"?, "node_type", "action", "template" }` for `POST /prompt`.
#[derive(Deserialize)]
struct PromptUpsertReq {
    #[serde(default)]
    prompt_group: Option<String>,
    node_type: String,
    action: String,
    template: String,
}

/// `POST /prompt`: upserts a `(prompt_group, node_type, action)` template.
async fn prompt_upsert(
    State(state): State<AppState>,
    WireJson(req): WireJson<PromptUpsertReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(req.prompt_group.as_deref())?;
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    state
        .settings
        .prompt_upsert(&group, &req.node_type, &req.action, &req.template)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?prompt_group=&node_type=&action=` for `DELETE /prompt`.
#[derive(Deserialize)]
struct PromptKeyParam {
    #[serde(default)]
    prompt_group: Option<String>,
    node_type: String,
    action: String,
}

/// `DELETE /prompt?[prompt_group=&]node_type=&action=`: 204 if removed, 404 if
/// absent. Scoped to the group, so a delete can never reach a sibling's body.
async fn prompt_delete(
    State(state): State<AppState>,
    Query(q): Query<PromptKeyParam>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(q.prompt_group.as_deref())?;
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    if state
        .settings
        .prompt_delete(&group, &q.node_type, &q.action)
        .await?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no prompt template for prompt_group={:?} node_type={:?} action={:?}",
            group.as_str(),
            q.node_type,
            q.action
        )))
    }
}

// ---------------------------------------------------------------------------
// PG — per-node-type summarization granularity HTTP shim.
//
// Projects the `hylla-settings` granularity repo (DL-297 obligation 3) onto the
// wire. The FULL `(prompt_group, node_type)` key travels in both directions:
// the group axis exists so two groups can summarize the same node type
// differently, so a shim that dropped either half would let one group's choice
// govern the other's nodes. The value itself is opaque and passes through
// untouched — the vocabulary is the user's declaration, never this shim's.
// ---------------------------------------------------------------------------

/// One granularity declaration on the wire (`GET /granularity`); `updated_at` =
/// Unix seconds, matching [`PromptRow`].
#[derive(Serialize)]
struct GranularityRow {
    prompt_group: String,
    node_type: String,
    granularity: String,
    updated_at: i64,
}

impl From<NodeTypeGranularity> for GranularityRow {
    /// Both key halves travel as their own fields: a client that cannot see
    /// which group answered cannot write the value back into the same one.
    fn from(g: NodeTypeGranularity) -> Self {
        GranularityRow {
            prompt_group: g.prompt_group.as_str().to_owned(),
            node_type: g.node_type,
            granularity: g.granularity,
            updated_at: g.updated_at.unix_timestamp(),
        }
    }
}

impl From<GranularityError> for SettingsHttpError {
    /// An undeclared key is a 404 carrying the repo's own message, which names
    /// BOTH halves — never a substituted value. An absent declaration is not a
    /// user decision, and a shim that invented one would hide from the caller
    /// the very declaration they still owe.
    fn from(e: GranularityError) -> Self {
        // Rendered before the match so the 404 body stays the repo's wording and
        // cannot drift from it.
        let msg = e.to_string();
        match e {
            GranularityError::NotFound { .. } => SettingsHttpError::NotFound(msg),
            GranularityError::Settings(inner) => SettingsHttpError::Settings(inner),
        }
    }
}

/// `?prompt_group=&node_type=` for `GET /granularity`.
#[derive(Deserialize)]
struct GranularityGetParams {
    #[serde(default)]
    prompt_group: Option<String>,
    node_type: String,
}

/// `GET /granularity?[prompt_group=&]node_type=`: the granularity declared for
/// ONE `(group, node type)`, or a 404 when the user declared none.
async fn granularity_get(
    State(state): State<AppState>,
    Query(q): Query<GranularityGetParams>,
) -> Result<Json<GranularityRow>, SettingsHttpError> {
    let group = wire_group(q.prompt_group.as_deref())?;
    let found = state.settings.granularity_get(&group, &q.node_type).await?;
    Ok(Json(GranularityRow::from(found)))
}

/// `{ "prompt_group"?, "node_type", "granularity" }` for `POST /granularity`.
#[derive(Deserialize)]
struct GranularitySetReq {
    #[serde(default)]
    prompt_group: Option<String>,
    node_type: String,
    granularity: String,
}

/// `POST /granularity`: declares the granularity for `(group, node type)`.
///
/// `granularity` is forwarded verbatim — no trim, no fold. A value this shim
/// rewrote is a value Hylla decided.
async fn granularity_set(
    State(state): State<AppState>,
    WireJson(req): WireJson<GranularitySetReq>,
) -> Result<StatusCode, SettingsHttpError> {
    let group = wire_group(req.prompt_group.as_deref())?;
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    state
        .settings
        .granularity_set(&group, &req.node_type, &req.granularity)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Em4c — per-algo model-settings HTTP shims (mirrors the Tauri
// `hylla_model_settings_*` commands so browser-context Playwright hits the same
// vocabulary). Model settings live in the flat `settings` KV under the SHARED
// canonical `models.<algo_id>` key ([`hylla_settings::model_setting_key`], S1 —
// one key across MCP/Tauri/devserver, never the old divergent `model_settings.`
// namespace); `AlgoModelSetting::validate` gates every upsert BEFORE the write
// (invalid = loud 400, nothing persisted).
// ---------------------------------------------------------------------------

/// One per-algo model setting on the wire (Em4c): routing `algo_id` + its
/// validated [`AlgoModelSetting`] payload; `updated_at` (Unix seconds) is
/// OUTPUT-only. Byte-identical field shape to the Tauri `ModelSettingWire`.
/// `deny_unknown_fields`: a typo'd top-level wire key fails loud instead of
/// silently dropping.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelSettingWire {
    algo_id: String,
    setting: AlgoModelSetting,
    #[serde(default)]
    updated_at: i64,
}

/// Core of `GET /model_settings`: drains the flat settings KV, keeps only
/// `model_settings.*` rows, strips the prefix back to `algo_id`, deserializes
/// each value. A row that fails to deserialize is a LOUD corrupt-row 500 (names
/// the key) — never silently skipped. Factored out of the handler so the
/// co-located test exercises it against a real in-memory `SettingsDb`.
async fn fetch_model_settings(
    settings: &SettingsDb,
) -> Result<Vec<ModelSettingWire>, SettingsHttpError> {
    let listing = settings.setting_list(None).await?;
    let mut out = Vec::new();
    for entry in listing.items {
        let Some(algo_id) = strip_model_setting_prefix(&entry.key) else {
            continue;
        };
        let setting: AlgoModelSetting = serde_json::from_value(entry.value).map_err(|e| {
            SettingsHttpError::Settings(SettingsError::CorruptRow(format!(
                "model setting {:?}: {e}",
                entry.key
            )))
        })?;
        out.push(ModelSettingWire {
            algo_id: algo_id.to_owned(),
            setting,
            updated_at: entry.updated_at.unix_timestamp(),
        });
    }
    Ok(out)
}

/// Core of `POST /model_settings`: validates the payload against its `algo_id`
/// BEFORE any write (invalid domain/token/cap/margin or non-canonical `algo_id`
/// = loud [`SettingsHttpError::Bad`] 400, nothing persisted), then creates
/// atomically when `create_only` is true or preserves the legacy upsert
/// behavior otherwise.
async fn store_model_setting(
    settings: &SettingsDb,
    wire: &ModelSettingWire,
    create_only: bool,
) -> Result<(), SettingsHttpError> {
    wire.setting
        .validate(&wire.algo_id)
        .map_err(|e| SettingsHttpError::Bad(e.to_string()))?;
    let value = serde_json::to_value(&wire.setting)
        .map_err(|e| SettingsHttpError::Bad(format!("serialize model setting: {e}")))?;
    let key = model_setting_key(&wire.algo_id);
    if create_only {
        if !settings.setting_create(&key, &value).await? {
            return Err(SettingsHttpError::Conflict(format!(
                "model setting for algo_id {:?} already exists",
                wire.algo_id
            )));
        }
    } else {
        settings.setting_set(&key, &value).await?;
    }
    Ok(())
}

/// `GET /model_settings`: all per-algo model settings, fully drained.
async fn model_settings_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<ModelSettingWire>>, SettingsHttpError> {
    Ok(Json(fetch_model_settings(&state.settings).await?))
}

/// Query intent for `POST /model_settings`; absent/false preserves upsert.
#[derive(Default, Deserialize)]
struct ModelSettingWriteParams {
    #[serde(default)]
    create_only: bool,
}

/// `POST /model_settings`: upserts by default; `?create_only=true` requests an
/// atomic create (duplicate = typed 409). Invalid payload = 400 with no row.
async fn model_settings_upsert(
    State(state): State<AppState>,
    Query(params): Query<ModelSettingWriteParams>,
    WireJson(wire): WireJson<ModelSettingWire>,
) -> Result<StatusCode, SettingsHttpError> {
    // Validate BEFORE taking the write-lock so a malformed payload 400s without
    // contending the lock (fail-loud, nothing lands).
    wire.setting
        .validate(&wire.algo_id)
        .map_err(|e| SettingsHttpError::Bad(e.to_string()))?;
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    store_model_setting(&state.settings, &wire, params.create_only).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?algo_id=<id>` for `DELETE /model_settings`.
#[derive(Deserialize)]
struct AlgoIdParam {
    algo_id: String,
}

/// `DELETE /model_settings?algo_id=<id>`: 204 if removed, 404 if absent.
async fn model_settings_delete(
    State(state): State<AppState>,
    Query(q): Query<AlgoIdParam>,
) -> Result<StatusCode, SettingsHttpError> {
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    if state
        .settings
        .setting_delete(&model_setting_key(&q.algo_id))
        .await?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(SettingsHttpError::NotFound(format!(
            "no model setting for algo_id {:?}",
            q.algo_id
        )))
    }
}

// ---------------------------------------------------------------------------
// Declaration doors — workflow definitions + agent routes.
//
// Mirrors the Tauri `hylla_workflow_*` / `hylla_routes_*` commands so a browser
// FE and the desktop cannot decide the SAME declaration differently. Neither
// shim screens anything itself: both go through the shared write doors
// (`WorkflowDefinition::persist`, `SettingsDb::routes_set`), which own the
// validate + schema-version gates and the env-NAME screen.
// ---------------------------------------------------------------------------

/// One `workflow_defs` row projected for a listing: identity and stamp only.
///
/// The DAG body is absent by design — a list screen renders names, and shipping
/// bodies here would hand out definitions that never passed
/// [`WorkflowDefinition::load`]'s read gates. `GET /workflow_def` is the gated
/// door to a body.
#[derive(Serialize)]
struct WorkflowDefSummary {
    id: String,
    name: String,
    schema_version: i64,
    updated_at: i64,
}

/// Renders every violation as `Code at path: message`.
///
/// [`WorkflowPersistError::Invalid`]'s own `Display` renders a COUNT, which
/// tells an author nothing about which node to fix. Byte-identical to the Tauri
/// command's rendering, so one declaration yields one message on both
/// transports.
fn render_violations(violations: &[ValidationError]) -> String {
    let detail = violations
        .iter()
        .map(|v| format!("{:?} at {}: {}", v.code, v.path, v.message))
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "workflow definition failed validation ({} violations): {detail}",
        violations.len()
    )
}

/// [`WorkflowPersistError`] → the shim's typed error; branches on the variant,
/// never a message substring.
///
/// A definition the caller supplied and the gates refused is a 400 the caller
/// can act on. A stored envelope that no longer deserializes or disagrees with
/// its indexed columns is corruption no request could have caused, so it joins
/// the 500 group rather than blaming the client.
fn workflow_http_error(err: WorkflowPersistError) -> SettingsHttpError {
    match err {
        WorkflowPersistError::Invalid(violations) => {
            SettingsHttpError::Bad(render_violations(&violations))
        }
        // A composite the declaration named but no library declares is the
        // AUTHOR's error, exactly like a validation violation — a 400 naming the
        // composite, never a 500 blaming storage.
        e @ (WorkflowPersistError::SchemaVersionMismatch { .. }
        | WorkflowPersistError::Composite(_)) => SettingsHttpError::Bad(e.to_string()),
        WorkflowPersistError::Settings(e) => SettingsHttpError::Settings(e),
        e @ (WorkflowPersistError::Json(_) | WorkflowPersistError::EnvelopeMismatch { .. }) => {
            SettingsHttpError::Settings(SettingsError::CorruptRow(e.to_string()))
        }
    }
}

/// `GET /workflow`: every declared definition, fully drained (definition sets
/// are small — no `limit`, so no cap to report).
async fn workflow_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<WorkflowDefSummary>>, SettingsHttpError> {
    let listing = state.settings.workflow_list(None).await?;
    Ok(Json(
        listing
            .items
            .into_iter()
            .map(|row| WorkflowDefSummary {
                id: row.id,
                name: row.name,
                schema_version: row.schema_version,
                updated_at: row.updated_at.unix_timestamp(),
            })
            .collect(),
    ))
}

/// `POST /workflow`: declares a definition (upsert on its `id`).
///
/// Deserialization is its own step so a body that is not a DAG document at all
/// is named as a shape error rather than reaching the DAG gates. A definition
/// failing static validation or carrying a foreign `schema_version` is a 400
/// naming the violating codes and paths, and NOTHING is written — the engine
/// never sees a definition it cannot run.
async fn workflow_upsert(
    State(state): State<AppState>,
    WireJson(body): WireJson<serde_json::Value>,
) -> Result<StatusCode, SettingsHttpError> {
    let def: WorkflowDefinition = serde_json::from_value(body).map_err(|e| {
        SettingsHttpError::Bad(format!(
            "workflow definition is not a valid DAG document: {e}"
        ))
    })?;
    // ENV-2: serialize settings.db writers (the shape 400 above stays lock-free).
    let _write = state.write_lock.lock().await;
    def.persist(&state.settings)
        .await
        .map_err(workflow_http_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `?id=<id>` for `GET /workflow_def`.
#[derive(Deserialize)]
struct WorkflowIdParam {
    id: String,
}

/// `GET /workflow_def?id=<id>`: one definition, or JSON `null` on a miss —
/// never a substituted default.
///
/// Reads through [`WorkflowDefinition::load`], so a stored body that no longer
/// parses, agrees with its envelope, or validates is surfaced loud instead of
/// handed back.
async fn workflow_get(
    State(state): State<AppState>,
    Query(q): Query<WorkflowIdParam>,
) -> Result<Json<Option<serde_json::Value>>, SettingsHttpError> {
    let loaded = WorkflowDefinition::load(&state.settings, &q.id)
        .await
        .map_err(workflow_http_error)?;
    let Some(def) = loaded else {
        return Ok(Json(None));
    };
    let value = serde_json::to_value(&def).map_err(|e| {
        SettingsHttpError::Settings(SettingsError::CorruptRow(format!(
            "workflow definition {:?}: {e}",
            q.id
        )))
    })?;
    Ok(Json(Some(value)))
}

/// One `agent_routes` row on the wire (DL-188's declared `agent_type` binding);
/// field shape identical to the Tauri `AgentRouteWire`.
///
/// `upstream_env_names` carries variable NAMES only. There is deliberately NO
/// env-VALUE field: values live in the environment and are read at spawn time,
/// and [`SettingsDb::routes_set`] refuses a non-NAME element ahead of
/// serialization. `updated_at` (Unix seconds) is OUTPUT-only — the repo
/// restamps it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRouteWire {
    agent_type: String,
    kind: String,
    profile_name: String,
    model: String,
    base_policy_ref: String,
    upstream_command: String,
    #[serde(default)]
    upstream_args: Vec<String>,
    #[serde(default)]
    upstream_env_names: Vec<String>,
    #[serde(default)]
    updated_at: i64,
}

impl AgentRouteWire {
    /// [`AgentRouteRow`] → wire.
    fn from_row(r: AgentRouteRow) -> Self {
        AgentRouteWire {
            agent_type: r.agent_type,
            kind: r.kind,
            profile_name: r.profile_name,
            model: r.model,
            base_policy_ref: r.base_policy_ref,
            upstream_command: r.upstream_command,
            upstream_args: r.upstream_args,
            upstream_env_names: r.upstream_env_names,
            updated_at: r.updated_at.unix_timestamp(),
        }
    }

    /// Wire → [`AgentRouteRow`]. `updated_at` is copied from the
    /// startup-captured `donor` (its type is un-nameable here, same workaround
    /// as [`HarnessWire`]); `routes_set` restamps before the row lands.
    fn into_row(self, donor: &HarnessProfile) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: self.agent_type,
            kind: self.kind,
            profile_name: self.profile_name,
            model: self.model,
            base_policy_ref: self.base_policy_ref,
            upstream_command: self.upstream_command,
            upstream_args: self.upstream_args,
            upstream_env_names: self.upstream_env_names,
            updated_at: donor.updated_at,
            // The wire carries no deny-set field yet, so there is nothing to
            // declare here and ABSENT is the only honest value.
            deny_set_ref: None,
        }
    }
}

/// `GET /routes`: every declared route ordered by `agent_type`, fully drained.
async fn routes_list(
    State(state): State<AppState>,
) -> Result<Json<Vec<AgentRouteWire>>, SettingsHttpError> {
    let listing = state.settings.routes_list(None).await?;
    Ok(Json(
        listing
            .items
            .into_iter()
            .map(AgentRouteWire::from_row)
            .collect(),
    ))
}

/// `POST /routes`: declares a route (upsert on `agent_type`).
///
/// An `upstream_env_names` element that is not a canonical variable NAME is a
/// 400 raised before serialization, so a pasted secret VALUE never reaches
/// disk; the refusal names the column and position and never the element. An
/// `agent_type` that could not serve as a lookup key is the same 400 class.
async fn routes_set(
    State(state): State<AppState>,
    WireJson(wire): WireJson<AgentRouteWire>,
) -> Result<StatusCode, SettingsHttpError> {
    let row = wire.into_row(&state.harness_ts_donor);
    // ENV-2: serialize settings.db writers.
    let _write = state.write_lock.lock().await;
    state.settings.routes_set(&row).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    //! Wire-mapping regression cover for the D2 shim. Router round-trips need a
    //! `tower::ServiceExt` dev-dep this crate does not carry, so these lock the
    //! pure, D2-specific logic directly: token↔enum parsing (loud on unknown)
    //! and the typed-error → HTTP-status map. Full CRUD is exercised end-to-end
    //! by the settings suite in `hylla-settings` + the curl round-trips.

    use super::*;

    /// Every known trust-kind token round-trips; an unknown token is a loud
    /// `Bad` (400), never a silent default.
    #[test]
    fn trust_kind_tokens_round_trip_and_reject() {
        assert!(matches!(parse_trust_kind("dir").unwrap(), TrustKind::Dir));
        assert!(matches!(parse_trust_kind("repo").unwrap(), TrustKind::Repo));
        assert_eq!(trust_kind_str(TrustKind::Dir), "dir");
        assert_eq!(trust_kind_str(TrustKind::Repo), "repo");
        assert!(matches!(
            parse_trust_kind("Dir"),
            Err(SettingsHttpError::Bad(_))
        ));
    }

    /// `trusted`/`denied` parse; `unknown` (absence-of-decision) can NEVER be
    /// set → loud `Bad`, guarding the trust-gate invariant at the wire.
    #[test]
    fn trust_decision_unknown_is_never_settable() {
        assert!(matches!(
            parse_trust_decision("trusted").unwrap(),
            TrustDecision::Trusted
        ));
        assert!(matches!(
            parse_trust_decision("denied").unwrap(),
            TrustDecision::Denied
        ));
        assert!(matches!(
            parse_trust_decision("unknown"),
            Err(SettingsHttpError::Bad(_))
        ));
        // Yet `unknown` is a valid OUTPUT token (a check miss).
        assert_eq!(trust_decision_str(TrustDecision::Unknown), "unknown");
    }

    /// v11 wire contract: `argv` survives `HarnessWire` VERBATIM as a list.
    /// A join/split round-trip would turn `"two words"` into two elements —
    /// the shell splitting `hylla-harness/src/profile.rs` forbids (DL-168).
    /// Donor comes from a REAL `SettingsDb` (its `updated_at` type is
    /// un-nameable here).
    #[tokio::test]
    async fn harness_wire_preserves_argv_element_containing_space() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles().await.expect("seed");
        let donor = db
            .harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("seeded row");

        let mut profile = donor.clone();
        profile.name = "spacey".into();
        profile.argv = vec!["claude".into(), "-p".into(), "two words".into()];

        let back = HarnessWire::from_profile(profile.clone())
            .into_profile(&donor)
            .expect("into_profile");

        assert_eq!(back.argv.len(), 3, "argv re-split: {:?}", back.argv);
        assert_eq!(back, profile);
    }

    /// output_mode / auth_mode tokens parse and reject loudly.
    #[test]
    fn mode_tokens_round_trip_and_reject() {
        assert!(matches!(
            parse_output_mode("jsonl").unwrap(),
            OutputMode::Jsonl
        ));
        assert_eq!(output_mode_str(OutputMode::Text), "text");
        assert!(matches!(
            parse_output_mode("yaml"),
            Err(SettingsHttpError::Bad(_))
        ));
        assert!(matches!(
            parse_auth_mode("api_key").unwrap(),
            ApiAuthMode::ApiKey
        ));
        assert_eq!(auth_mode_str(ApiAuthMode::Subscription), "subscription");
        assert!(matches!(
            parse_auth_mode("oauth"),
            Err(SettingsHttpError::Bad(_))
        ));
    }

    /// The typed-error → status map: `Bad`/input-rejections = 400, absent-row =
    /// 404 (delete-miss + `PromptNotFound`), the LOCAL `Conflict` variant = 409,
    /// and corruption/backend = 500. Locks the D2/Em4 transport contract.
    /// `ProfileInUse` → 409 is locked by
    /// `harness_delete_of_a_referenced_profile_is_a_conflict` below; the two
    /// trust 409s — `TrustReserveLost` and `TrustReleaseNotHeld` — are asserted
    /// nowhere in this module.
    #[test]
    fn error_status_map() {
        let status = |e: SettingsHttpError| e.into_response().status();
        assert_eq!(
            status(SettingsHttpError::Bad("x".into())),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(SettingsHttpError::NotFound("x".into())),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(SettingsHttpError::Conflict("x".into())),
            StatusCode::CONFLICT
        );
        assert_eq!(
            status(SettingsHttpError::Settings(SettingsError::PromptNotFound {
                prompt_group: DEFAULT_PROFILE.clone(),
                node_type: "n".into(),
                action: "a".into(),
            })),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(SettingsHttpError::Settings(SettingsError::InvalidTimeout {
                name: "p".into(),
            })),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(SettingsHttpError::Settings(
                SettingsError::UnknownTrustDecision { path: "/p".into() }
            )),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(SettingsHttpError::Settings(SettingsError::CorruptRow(
                "bad".into()
            ))),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    /// An exhausted delete-race budget answers 503 with `Retry-After`
    /// (RFC 9110 15.6.4, 10.2.3). Driven through the real `IntoResponse` — the
    /// mapping the FE actually sees — because a `SettingsError`-level check
    /// passes whatever the transport does.
    #[test]
    fn delete_race_exhaustion_is_a_retryable_503() {
        let response = SettingsHttpError::Settings(SettingsError::DeleteRaceExhausted {
            name: "claude".into(),
            attempts: 8,
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|v| v.to_str().expect("Retry-After is ASCII")),
            Some("1"),
            "delay-seconds names the retry delay (RFC 9110 10.2.3)"
        );
    }

    /// An exhausted settings-write lock budget answers 503 with `Retry-After`
    /// (RFC 9110 15.6.4, 10.2.3), the same arm as the delete race: both are
    /// contention budgets, not server faults. Driven through the real
    /// `IntoResponse` — the mapping the FE actually sees — because a
    /// `SettingsError`-level check passes whatever the transport does.
    #[test]
    fn lock_retry_exhaustion_is_a_retryable_503() {
        let response = SettingsHttpError::Settings(SettingsError::LockRetryExhausted {
            attempts: 8,
            primary_code: 5,
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|v| v.to_str().expect("Retry-After is ASCII")),
            Some("1"),
            "delay-seconds names the retry delay (RFC 9110 10.2.3)"
        );
    }

    /// `DELETE /harness` on a profile an `agent_routes` row still names is a 409,
    /// not a 400: the request is well-formed and what refuses it is the naming
    /// route, which the caller re-points or otherwise clears before resubmitting
    /// the same request. Driven through the REAL handler
    /// against a REAL `SettingsDb` so the status the FE sees is what is asserted —
    /// a `SettingsError`-level check would pass while the transport mapped it to
    /// anything at all. The body must name the referencing KEY and none of the
    /// route's declaration columns; sentinels in argv / env-NAME catch a widening.
    #[tokio::test]
    async fn harness_delete_of_a_referenced_profile_is_a_conflict() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let donor = db
            .harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("seeded row");
        let stamp = donor.updated_at;
        let route = |profile: &str| AgentRouteRow {
            agent_type: "enricher".to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: profile.to_owned(),
            model: "opus".to_owned(),
            base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["ENV_NAME_SENTINEL".to_owned()],
            updated_at: stamp,
            deny_set_ref: None,
        };
        db.routes_set(&route("claude")).await.expect("route");

        let state = AppState {
            api: Arc::new(LiveFeApi::new(Arc::new(
                LibsqlStorage::open_in_memory().await.expect("corpus"),
            ))),
            settings: Arc::new(db),
            harness_ts_donor: Arc::new(donor),
            write_lock: Arc::new(Mutex::new(())),
        };
        let delete_claude = || {
            harness_delete(
                State(state.clone()),
                Query(NameParam {
                    name: "claude".to_owned(),
                }),
            )
        };

        let refused = delete_claude().await.into_response();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
        let body = axum::body::to_bytes(refused.into_body(), 64 * 1024)
            .await
            .expect("body");
        let text = String::from_utf8(body.to_vec()).expect("utf8 body");
        assert!(text.contains("enricher"), "no referencing key: {text}");
        for leaked in [
            "--ARGV-SENTINEL",
            "ENV_NAME_SENTINEL",
            "packaging/lagom",
            "opus",
        ] {
            assert!(
                !text.contains(leaked),
                "409 body leaked a non-key column {leaked:?}: {text}"
            );
        }

        // Re-declaring the route onto another profile retires the reference.
        state
            .settings
            .routes_set(&route("codex"))
            .await
            .expect("re-point");
        assert_eq!(
            delete_claude().await.into_response().status(),
            StatusCode::NO_CONTENT
        );
    }

    /// The 409 the profile delete raises has a door the caller can walk through:
    /// retire the naming route, and the SAME profile request then succeeds.
    /// Driven through the REAL handlers against a REAL `SettingsDb` because the
    /// status the FE sees is the subject — a `SettingsDb`-level check passes
    /// whatever the transport maps it to. 204 and not 200 on the retirement:
    /// there is no body to return, matching the sibling harness/prompt/
    /// model-settings deletes so the FE reads one shape. An absent key is 404
    /// and not a silent 2xx, or "already retired" and "never existed" become
    /// indistinguishable; a padded key is 400, because it could never have been
    /// written and its trimmed twin may still be live.
    #[tokio::test]
    async fn route_delete_is_the_door_out_of_the_profile_in_use_conflict() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let donor = db
            .harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("seeded row");
        db.routes_set(&AgentRouteRow {
            agent_type: "enricher".to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: "claude".to_owned(),
            model: "opus".to_owned(),
            base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["ENV_NAME_SENTINEL".to_owned()],
            updated_at: donor.updated_at,
            deny_set_ref: None,
        })
        .await
        .expect("route");

        let state = AppState {
            api: Arc::new(LiveFeApi::new(Arc::new(
                LibsqlStorage::open_in_memory().await.expect("corpus"),
            ))),
            settings: Arc::new(db),
            harness_ts_donor: Arc::new(donor),
            write_lock: Arc::new(Mutex::new(())),
        };
        let delete_profile = || {
            harness_delete(
                State(state.clone()),
                Query(NameParam {
                    name: "claude".to_owned(),
                }),
            )
        };
        let delete_route = |key: &str| {
            routes_delete(
                State(state.clone()),
                Query(RouteKeyParam {
                    agent_type: key.to_owned(),
                }),
            )
        };

        assert_eq!(
            delete_profile().await.into_response().status(),
            StatusCode::CONFLICT,
            "a referenced profile must still refuse"
        );
        assert_eq!(
            delete_route("enricher").await.into_response().status(),
            StatusCode::NO_CONTENT,
            "retiring the route must succeed"
        );
        assert!(
            state
                .settings
                .routes_get("enricher")
                .await
                .expect("lookup")
                .is_none(),
            "the retired route is still readable"
        );
        assert_eq!(
            delete_profile().await.into_response().status(),
            StatusCode::NO_CONTENT,
            "the unreferenced profile must now go"
        );
        assert_eq!(
            delete_route("enricher").await.into_response().status(),
            StatusCode::NOT_FOUND,
            "a second retirement of the same key must be a 404"
        );
        assert_eq!(
            delete_route(" enricher").await.into_response().status(),
            StatusCode::BAD_REQUEST,
            "a padded key must be refused, never answered as a miss"
        );
    }

    /// A route declaring a non-NAME `upstream_env_names` element is a 400, not a
    /// 500: the declaration is the caller's and only the caller can correct it,
    /// so a 500 would blame the server and tell the FE to retry an unfixable
    /// request. The refusal is raised by the REAL repo and mapped through the
    /// REAL `IntoResponse`, because a `SettingsError`-level check passes
    /// whatever the transport does. The body must locate the element — column
    /// plus position, which the caller still holds — and must NOT carry the
    /// element itself: it may BE the pasted secret the screen exists to catch.
    #[tokio::test]
    async fn route_env_name_refusal_is_a_400_locating_the_element_without_echoing_it() {
        // Credential-SHAPED and credential-free: one undifferentiated run past
        // MAX_SEGMENT_LEN, at position 1 so a hardcoded 0 cannot pass.
        let placeholder = "QZSYNTHETICPLACEHOLDERVALUE9X4TVB8";
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let donor = db
            .harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("seeded row");
        let route = AgentRouteRow {
            agent_type: "enricher".to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: donor.name.clone(),
            model: "opus".to_owned(),
            base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned(), placeholder.to_owned()],
            updated_at: donor.updated_at,
            deny_set_ref: None,
        };

        let err = db.routes_set(&route).await.expect_err("must refuse");
        assert!(
            matches!(err, SettingsError::InvalidRouteEnvName { .. }),
            "the screen raised something else: {err:?}"
        );
        let response = SettingsHttpError::from(err).into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        let text = String::from_utf8(body.to_vec()).expect("utf8 body");
        assert!(
            text.contains("upstream_env_names"),
            "400 body does not name the column: {text}"
        );
        assert!(
            text.contains("element 1"),
            "400 body does not locate the position: {text}"
        );
        assert!(
            !text.contains(placeholder),
            "400 body echoed the rejected element: {text}"
        );
    }

    /// A minimal valid model-setting payload (model id only).
    fn model_setting(model: &str) -> AlgoModelSetting {
        AlgoModelSetting {
            model: model.into(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            embedding_dim: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        }
    }

    /// `store_model_setting` + `fetch_model_settings` against a REAL in-memory
    /// `SettingsDb` (no mocks): valid upsert round-trips; an invalid payload
    /// 400s BEFORE the write so nothing leaks; the list prefix-strip recovers
    /// `algo_id` exactly; delete-miss surfaces via `setting_delete` = false.
    #[tokio::test]
    async fn model_settings_crud_validation_and_no_leak() {
        let db = SettingsDb::open_in_memory().await.expect("open");

        let mut s = model_setting("openai/gpt-x");
        s.max_input_tokens = Some(8000);
        store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: s,
                updated_at: 0,
            },
            false,
        )
        .await
        .expect("upsert");

        let listed = fetch_model_settings(&db).await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].algo_id, "summary");
        assert_eq!(listed[0].setting.model, "openai/gpt-x");
        assert_eq!(listed[0].setting.max_input_tokens, Some(8000));
        assert!(listed[0].updated_at > 0);

        // Invalid fallback_policy → loud `Bad` (400), nothing persisted.
        let mut bad = model_setting("m");
        bad.fallback_policy = Some("nope".into());
        assert!(matches!(
            store_model_setting(
                &db,
                &ModelSettingWire {
                    algo_id: "embed".into(),
                    setting: bad,
                    updated_at: 0,
                },
                false,
            )
            .await,
            Err(SettingsHttpError::Bad(_))
        ));
        assert_eq!(
            fetch_model_settings(&db).await.expect("list2").len(),
            1,
            "invalid setting never persisted"
        );

        // Non-canonical algo_id (uppercase) also 400s.
        assert!(matches!(
            store_model_setting(
                &db,
                &ModelSettingWire {
                    algo_id: "Summary".into(),
                    setting: model_setting("m"),
                    updated_at: 0,
                },
                false,
            )
            .await,
            Err(SettingsHttpError::Bad(_))
        ));

        // Delete removes; a re-delete reports false (absent).
        assert!(
            db.setting_delete(&model_setting_key("summary"))
                .await
                .expect("del")
        );
        assert!(
            !db.setting_delete(&model_setting_key("summary"))
                .await
                .expect("re-del")
        );
        assert!(fetch_model_settings(&db).await.expect("list3").is_empty());
    }

    /// S4: a typo'd top-level wire key is a LOUD deserialize error (would surface
    /// as a 400 via `WireJson`), never silently dropped. `deny_unknown_fields`.
    #[test]
    fn unknown_wire_field_is_a_loud_deserialize_error() {
        // `ModelSettingWire` derives no `Debug`, so match the Result directly
        // rather than `expect_err` (which would require `T: Debug`).
        let err = match serde_json::from_value::<ModelSettingWire>(serde_json::json!({
            "algo_id": "summary",
            "setting": { "model": "m" },
            "updatd_at": 5
        })) {
            Ok(_) => panic!("typo field must fail loud"),
            Err(e) => e,
        };
        assert!(
            err.to_string().contains("unknown field"),
            "deny_unknown_fields must reject `updatd_at`: {err}"
        );
    }

    /// S1: a devserver upsert lands under the canonical `models.<algo>` key (the
    /// shared builder) and is recovered by the shared strip — proving parity with
    /// the MCP/Tauri surfaces (one row, no divergent `model_settings.` prefix).
    #[tokio::test]
    async fn upsert_lands_under_canonical_shared_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/gpt-x"),
                updated_at: 0,
            },
            false,
        )
        .await
        .expect("upsert");
        assert!(db.setting_get("models.summary").await.unwrap().is_some());
        assert!(
            db.setting_get("model_settings.summary")
                .await
                .unwrap()
                .is_none(),
            "no row under the old divergent namespace"
        );
        assert_eq!(model_setting_key("summary"), "models.summary");
    }

    /// Em4 HTTP-core parity: create-only succeeds once, duplicate maps to the
    /// typed 409 variant without changing the stored row, default upsert still
    /// edits, and validation rejects before an atomic create can write.
    #[tokio::test]
    async fn model_settings_atomic_create_conflict_then_upsert() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let key = model_setting_key("summary");

        store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/original"),
                updated_at: 0,
            },
            true,
        )
        .await
        .expect("atomic create");
        let original = db
            .setting_get(&key)
            .await
            .expect("read original")
            .expect("created row");

        let err = store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/challenger"),
                updated_at: 0,
            },
            true,
        )
        .await
        .expect_err("duplicate create must conflict");
        assert_eq!(err.into_response().status(), StatusCode::CONFLICT);
        assert_eq!(
            db.setting_get(&key)
                .await
                .expect("read after conflict")
                .expect("row remains"),
            original,
            "duplicate create changed stored bytes or timestamp"
        );

        store_model_setting(
            &db,
            &ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/edited"),
                updated_at: 0,
            },
            false,
        )
        .await
        .expect("legacy upsert");
        let edited = db
            .setting_get(&key)
            .await
            .expect("read edited")
            .expect("row remains");
        assert_ne!(edited.value, original.value, "upsert did not edit bytes");

        let mut invalid = model_setting("openai/invalid");
        invalid.fallback_policy = Some("not-a-policy".into());
        assert!(matches!(
            store_model_setting(
                &db,
                &ModelSettingWire {
                    algo_id: "embed".into(),
                    setting: invalid,
                    updated_at: 0,
                },
                true,
            )
            .await,
            Err(SettingsHttpError::Bad(_))
        ));
        assert!(
            db.setting_get(&model_setting_key("embed"))
                .await
                .expect("read invalid target")
                .is_none(),
            "invalid create wrote a row"
        );
    }

    // --- E4C-1B0F: dimension-first bootstrap off ONE injected cascade -------

    /// An EXPLICIT cascade (no process env read or mutated) for the injected
    /// bootstrap tests; always carries the pinned default bind address so
    /// [`resolve_addr`] is exercised off the same stack.
    fn explicit_cascade(extra: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(&format!("{DEFAULT_ADDR_TOML}{extra}"))
                .expect("valid toml"),
        );
        cascade
    }

    /// The shipped weights layer under the pinned address, plus an optional
    /// operator override layer on top — the stack `main` builds, minus env.
    fn weights_cascade(override_toml: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(&format!(
                "{DEFAULT_ADDR_TOML}{}",
                hylla_config::WEIGHTS_DEFAULTS_TOML
            ))
            .expect("shipped weights layer"),
        );
        if !override_toml.is_empty() {
            cascade.push(hylla_config::Layer::defaults(override_toml).expect("operator override"));
        }
        cascade
    }

    /// A complete `embed_content` route declaring NO batch bound — the only
    /// source left for one is the shipped definition. Authless local provider:
    /// resolution constructs a client and never issues a request.
    const ROUTE_WITHOUT_A_BATCH_BOUND: &str = "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"split\"\n\n[providers.ollama]\nbase_url = \"http://127.0.0.1:11434/v1\"\nauth_mode = \"none\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n";

    /// `Cascade::standard` reads the real process env, so an ambient batch
    /// declaration would answer for the shipped definition and falsify both
    /// tests below. Asserted unset — never mutated.
    fn assert_batch_env_unset() {
        for name in [
            "HYLLA_EMBEDDINGS__BATCH__MAX_BATCH_TOKENS",
            "HYLLA_EMBEDDINGS__BATCH__MAX_BATCH_ITEMS",
            "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS",
            "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_ITEMS",
        ] {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// An ingest this server serves plans a request off the SHIPPED definition
    /// when the operator declares no bound: the production defaults layer is the
    /// only batch source in the stack, and the resolver compiles no fallback.
    #[test]
    fn shipped_defaults_resolve_a_batch_bound_with_no_declaration() {
        assert_batch_env_unset();
        let mut cascade =
            Cascade::standard(&shipped_defaults_toml(), None).expect("the production defaults");
        cascade.push(
            hylla_config::Layer::defaults(ROUTE_WITHOUT_A_BATCH_BOUND).expect("valid route toml"),
        );
        let corpus_dim = Resolved {
            value: NonZeroU32::new(8).expect("nonzero"),
            provenance: hylla_config::Provenance::Default,
        };
        hylla_ingest::resolve_content_embedding_runtime(&cascade, &corpus_dim)
            .expect("a route declaring no batch bound resolves through the shipped definition");
    }

    /// Precedence is the contract: the definition sits UNDER the `--config`
    /// layer, so a declared bound wins and still names the file that declared it.
    #[test]
    fn a_declared_batch_bound_outranks_the_shipped_definition() {
        assert_batch_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).expect("utf8 tempdir");
        std::fs::write(
            path.as_std_path(),
            "[embeddings.batch]\nmax_batch_tokens = 7\n",
        )
        .expect("write the operator config");

        let cascade = Cascade::standard(&shipped_defaults_toml(), Some(&path))
            .expect("the production defaults under an operator file");
        let resolved: Resolved<i64> = cascade
            .resolve("embeddings.batch.max_batch_tokens")
            .expect("a declared bound resolves");
        assert_eq!(resolved.value, 7);
        assert_eq!(resolved.provenance, hylla_config::Provenance::File(path));
    }

    /// One retracted node (veracity 0.0) carrying a unique FTS term.
    async fn retracted_corpus(term: &str) -> Arc<dyn Storage> {
        use hylla_model::{ChangeSet, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        let artifact = ArtifactRef::new("github.com/hylla-io/devserver-weights", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: NodeIdBuilder::new(&artifact)
                            .segment("retracted.rs")
                            .build(),
                        scope: scope.clone(),
                        kind: "code.Function".into(),
                        name: term.into(),
                        locator: None,
                        content: None,
                        veracity: Some(0.0),
                        embedding_rejected: false,
                    },
                    version: SnapshotWindow::open(Snapshot::new(1)),
                    enrichment: None,
                }],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        Arc::new(storage)
    }

    /// The devserver's FE surface blends on the OPERATOR's cascade: a declared
    /// `veracity_weight = 0.0` reaches ranking, so a retracted node keeps a
    /// non-zero score here exactly as it does on the MCP leg over one corpus.
    #[tokio::test]
    async fn live_api_ranks_on_the_declared_weights_not_the_shipped_defaults() {
        let term = "devserverweightsterm";
        let storage = retracted_corpus(term).await;
        let query = || SearchQuery {
            query: term.to_string(),
            ..Default::default()
        };
        let score = |page: Page<SearchHit>| {
            assert_eq!(page.items.len(), 1, "fixture must yield exactly one hit");
            page.items[0].score
        };

        let shipped = live_api(&weights_cascade(""), storage.clone()).expect("shipped weights");
        assert_eq!(
            score(shipped.search(query()).await.expect("search")),
            0.0,
            "control: the shipped veracity_weight fully suppresses a retracted node"
        );

        let declared = live_api(
            &weights_cascade("[weights]\nveracity_weight = 0.0\n"),
            storage,
        )
        .expect("declared weights");
        assert_ne!(
            score(declared.search(query()).await.expect("search")),
            0.0,
            "declared veracity_weight = 0.0 must reach ranking, not the compiled default"
        );
    }

    /// The shared cascade resolves the pinned default bind address; an invalid
    /// value is a loud parse failure (now surfaced BEFORE storage opens).
    #[test]
    fn resolve_addr_reads_the_injected_cascade_and_rejects_a_bad_value() {
        assert_eq!(
            resolve_addr(&explicit_cascade("")).expect("default addr"),
            "127.0.0.1:4952".parse::<SocketAddr>().unwrap()
        );
        let mut bad = Cascade::new();
        bad.push(hylla_config::Layer::defaults("fe_api_addr = \"not-an-addr\"\n").unwrap());
        assert!(resolve_addr(&bad).is_err(), "a bad address must fail loud");
    }

    /// The in-memory branch is dimension-first too: a configured width backs a
    /// REAL vector index at exactly that width, built by `ensure_schema`.
    #[tokio::test]
    async fn in_memory_branch_configures_the_injected_width_before_schema() {
        let cascade =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n");
        let (storage, dim) = open_corpus_storage(&cascade, None)
            .await
            .expect("in-memory dimension-first open");
        let index = Storage::vector(&storage).expect("a configured width backs a vector index");
        assert_eq!(index.dim(), NonZeroU32::new(8).unwrap());
        assert_eq!(
            dim.value,
            NonZeroU32::new(8).unwrap(),
            "the returned width must be the one the index was rendered at"
        );
    }

    /// No `models.embed_content` key = a typed REJECT at config resolution, and
    /// no corpus file or parent directory is created (DL-161: a vector-less
    /// corpus is not publishable, so it is never opened).
    #[tokio::test]
    async fn absent_declaration_is_refused_before_the_corpus_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("nested").join("db.sqlite3"))
            .expect("utf8 tempdir");

        // `LibsqlStorage` is not `Debug`, so match rather than `expect_err`.
        let err = match open_corpus_storage(&explicit_cascade(""), Some(&db_path)).await {
            Err(err) => err,
            Ok(_) => panic!("a missing embedding declaration must be refused"),
        };
        assert!(
            matches!(
                err.downcast_ref::<ContentRuntimeError>(),
                Some(ContentRuntimeError::CorpusWidthUnresolved)
            ),
            "expected a typed CorpusWidthUnresolved, got {err}"
        );
        assert!(!db_path.exists(), "no corpus file was created");
        assert!(
            !db_path.parent().expect("has parent").exists(),
            "no corpus parent directory was created"
        );
    }

    /// A configured model with NO width fails LOUD (typed `MissingEmbeddingDim`)
    /// BEFORE the `--db` parent directory or file is created.
    #[tokio::test]
    async fn missing_width_fails_before_creating_the_db_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("nested").join("db.sqlite3"))
            .expect("utf8 tempdir");
        let cascade = explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\n");

        // `LibsqlStorage` is not `Debug`, so match rather than `expect_err`.
        let err = match open_corpus_storage(&cascade, Some(&db_path)).await {
            Err(err) => err,
            Ok(_) => panic!("a configured model without a width must be refused"),
        };
        assert!(
            matches!(
                err.downcast_ref::<hylla_config::ConfigError>(),
                Some(hylla_config::ConfigError::MissingEmbeddingDim { algo_id })
                    if algo_id == "embed_content"
            ),
            "expected a typed MissingEmbeddingDim, got {err}"
        );
        assert!(!db_path.exists(), "no corpus file was created");
        assert!(
            !db_path.parent().expect("has parent").exists(),
            "no corpus parent directory was created"
        );
    }

    /// A width-A `--db` corpus reopened at width B fails LOUD from
    /// `ensure_schema` — the on-disk index is never rewritten at the rejected
    /// width, and the width-A reopen still succeeds.
    #[tokio::test]
    async fn width_a_db_reopened_at_width_b_fails_and_keeps_width_a() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path =
            Utf8PathBuf::from_path_buf(dir.path().join("db.sqlite3")).expect("utf8 tempdir");
        let entry = |dim: u32| {
            format!("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = {dim}\n")
        };

        drop(
            open_corpus_storage(&explicit_cascade(&entry(8)), Some(&db_path))
                .await
                .expect("width-A corpus created"),
        );
        assert!(
            open_corpus_storage(&explicit_cascade(&entry(16)), Some(&db_path))
                .await
                .is_err(),
            "a width-B reopen of a width-A corpus must be refused"
        );
        let (reopened, _) = open_corpus_storage(&explicit_cascade(&entry(8)), Some(&db_path))
            .await
            .expect("the width-A corpus is still usable");
        assert_eq!(
            Storage::vector(&reopened).expect("vector capability").dim(),
            NonZeroU32::new(8).unwrap()
        );
    }

    /// Seeds an [`EventRow`] for the `/workflow_events` core test.
    fn ev(id: &str, run: &str, name: &str, payload: serde_json::Value) -> EventRow {
        EventRow {
            id: id.into(),
            ts_ms: 1,
            scope: "step".into(),
            run_id: Some(run.into()),
            workflow: Some("wf".into()),
            step_key: Some("root/a".into()),
            name: name.into(),
            payload,
        }
    }

    /// `fetch_workflow_events` against a REAL in-memory `SettingsDb` (no mocks):
    /// 3 rows across 2 runs → id-ordered full replay; `run_id` filter isolates
    /// one run; `limit=1` clips + reports `truncated:true` (loud cap); `after`
    /// cursor yields strictly-later rows; payload is a first-class JSON value.
    #[tokio::test]
    async fn workflow_events_replay_filter_and_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.event_append(&ev("a", "r1", "step_started", serde_json::json!({"k": 1})))
            .await
            .expect("a");
        db.event_append(&ev("b", "r2", "step_started", serde_json::json!({"k": 2})))
            .await
            .expect("b");
        db.event_append(&ev(
            "c",
            "r1",
            "step_completed",
            serde_json::json!({"k": 3}),
        ))
        .await
        .expect("c");

        // Full replay: id order, no truncation.
        let all = fetch_workflow_events(&db, Some("0"), None, None)
            .await
            .expect("replay");
        let ids: Vec<_> = all.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(!all.truncated);
        // Payload is a real JSON object, not a re-encoded string.
        assert!(all.items[0].payload.is_object());
        assert_eq!(all.items[0].payload["k"], serde_json::json!(1));

        // run_id filter isolates r1 (a, c) — no bleed from r2's `b`.
        let r1 = fetch_workflow_events(&db, None, Some("r1"), None)
            .await
            .expect("r1");
        let r1_ids: Vec<_> = r1.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(r1_ids, ["a", "c"]);

        // limit=1 → clipped, truncated reported loud.
        let capped = fetch_workflow_events(&db, None, None, Some(1))
            .await
            .expect("cap");
        assert_eq!(capped.items.len(), 1);
        assert_eq!(capped.items[0].id, "a");
        assert!(capped.truncated);

        // after=b → strictly-later rows only (c), not b itself.
        let tail = fetch_workflow_events(&db, Some("b"), None, None)
            .await
            .expect("tail");
        let tail_ids: Vec<_> = tail.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(tail_ids, ["c"]);
    }

    /// The safe list is GET/HEAD/OPTIONS and nothing else. Proved with a method
    /// OUTSIDE any plausible deny-list enumeration: a deny-list over
    /// POST/PUT/PATCH/DELETE is indistinguishable from a safe-list under an
    /// enumeration, and under it a route registered with `any()` escapes.
    #[test]
    fn cors_verdict_safe_list_is_exactly_get_head_options() {
        let allowed = vec!["http://localhost:1420".to_string()];
        let foreign = HeaderValue::from_static("http://evil.invalid");

        for m in [Method::GET, Method::HEAD, Method::OPTIONS] {
            assert!(
                !cors_refused(&m, Some(&foreign), &allowed),
                "{m} is a safe method and must stay wide"
            );
        }

        let extension = Method::from_bytes(b"FROBNICATE").expect("valid HTTP token");
        for m in [
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::TRACE,
            extension,
        ] {
            assert!(
                cors_refused(&m, Some(&foreign), &allowed),
                "{m} is outside the safe list and must be refused"
            );
        }
    }

    /// An ABSENT Origin is non-browser tooling. Refusing it breaks every
    /// `APIRequestContext` caller while stopping no page: a browser cannot omit
    /// Origin on a cross-origin mutation.
    #[test]
    fn cors_verdict_never_refuses_an_absent_origin() {
        let allowed = vec!["http://localhost:1420".to_string()];
        for m in [Method::POST, Method::DELETE, Method::PUT] {
            assert!(!cors_refused(&m, None, &allowed), "{m} without Origin");
        }
    }

    /// A PRESENT value off the list is refused whether or not it decomposes.
    /// `null` is what a downgraded referrer policy actually sends, so an
    /// implementation treating an undecomposable value as absent-therefore-allowed
    /// admits the realistic attack.
    #[test]
    fn cors_verdict_refuses_a_present_origin_that_does_not_decompose() {
        let allowed = vec!["http://localhost:1420".to_string()];
        assert!(cors_refused(
            &Method::POST,
            Some(&HeaderValue::from_static("null")),
            &allowed
        ));
        let non_ascii = HeaderValue::from_bytes(b"\xff\xfe").expect("opaque header bytes");
        assert!(cors_refused(&Method::POST, Some(&non_ascii), &allowed));
    }

    /// Undeclared, BOTH loopback dev spellings pass, so the Playwright tier needs
    /// no operator action; a declaration ADDS to that set rather than replacing
    /// it, because `TAURI_DEV_HOST` moves the page origin off loopback entirely.
    #[test]
    fn cors_default_allowlist_carries_both_loopback_spellings() {
        let defaults = default_allowed_origins();
        assert!(defaults.iter().any(|o| o == "http://localhost:1420"));
        assert!(defaults.iter().any(|o| o == "http://127.0.0.1:1420"));

        let declared = HeaderValue::from_static("http://192.168.1.5:1420");
        assert!(cors_refused(&Method::POST, Some(&declared), &defaults));

        let mut widened = defaults.clone();
        widened.push("http://192.168.1.5:1420".to_string());
        assert!(!cors_refused(&Method::POST, Some(&declared), &widened));
    }

    /// The refusal NAMES the expected origins: a developer whose page origin
    /// moved reads the cause instead of an opaque 403.
    #[test]
    fn cors_refusal_body_names_every_expected_origin() {
        let defaults = default_allowed_origins();
        let body = cors_refusal_body(&defaults);
        for origin in &defaults {
            assert!(body.contains(origin), "refusal must name {origin}: {body}");
        }
    }

    /// GUARD (may only say NO): the `dev_cors` layer must be the LAST method call
    /// of the ONE router-construction statement, so nothing can be registered
    /// after it whatever the registration is called — axum applies a layer only to
    /// what exists when `layer` runs, and its registration entry points cannot be
    /// enumerated closed.
    ///
    /// TEXT HEURISTIC over this file, not a property of the built router: blind to
    /// a router assembled in another function, a layer applied through a variable,
    /// or a needle composed at runtime. Scan stops at the test module, whose own
    /// needles would otherwise match themselves.
    #[test]
    fn cors_layer_is_the_terminal_call_of_the_only_router_construction() {
        let src = include_str!("devserver.rs");
        let test_module = src
            .find("#[cfg(test)]")
            .expect("this file has a test module");
        let prod = &src[..test_module];

        assert_eq!(
            prod.matches("Router::").count(),
            1,
            "exactly ONE router construction may exist in production bytes"
        );

        let start = prod.find("Router::").expect("router construction");
        let stmt_end = start
            + prod[start..]
                .find(";\n")
                .expect("router statement terminator");
        let stmt = &prod[start..stmt_end];

        let last_call = stmt
            .rfind("\n        .")
            .expect("router statement is a chain of method calls");
        assert!(
            stmt[last_call..].trim_start().starts_with(".layer("),
            "the LAST call of the router statement must apply the layer, got: {}",
            &stmt[last_call..]
        );
        assert!(
            stmt[last_call..].contains("dev_cors"),
            "the terminal layer must be dev_cors, got: {}",
            &stmt[last_call..]
        );
    }

    /// An `AppState` over a REAL in-memory `settings.db` (seeded, so the
    /// `updated_at` donor exists) and a REAL in-memory corpus.
    async fn declaration_state() -> AppState {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        db.seed_default_harness_profiles().await.expect("seed");
        let donor = db
            .harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("seeded row");
        AppState {
            api: Arc::new(LiveFeApi::new(Arc::new(
                LibsqlStorage::open_in_memory().await.expect("corpus"),
            ))),
            settings: Arc::new(db),
            harness_ts_donor: Arc::new(donor),
            write_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Reads a handler response's `{"error":...}` / JSON body as text.
    async fn body_text(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .expect("body");
        String::from_utf8(bytes.to_vec()).expect("utf8 body")
    }

    /// A single-agent definition at the current schema version; `id` and `name`
    /// differ so a read-back that crossed the two is visible.
    fn declaration(id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": format!("name-of-{id}"),
            "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
            "graph": {
                "nodes": [
                    { "kind": "agent", "id": "a", "agent_type": "enrichment", "inputs": {} }
                ],
                "edges": []
            }
        })
    }

    /// The devserver's declaration gate, both directions in ONE observable: a
    /// VALID definition POSTed to the devserver reads back through the
    /// devserver's OWN read route, and an INVALID one is refused with a status
    /// and a body naming the violating code AND path, storing nothing.
    ///
    /// Driven through the REAL handlers against a REAL `SettingsDb`, because the
    /// status and body the browser FE sees are the subject — a
    /// `WorkflowDefinition`-level check passes whatever the transport does.
    ///
    /// The valid arm is the positive control: a gate that refused everything
    /// would fail here, so "refused" alone cannot pass this test.
    #[tokio::test]
    async fn a_workflow_declared_over_http_reads_back_and_an_invalid_one_is_refused() {
        let state = declaration_state().await;

        assert_eq!(
            workflow_upsert(State(state.clone()), WireJson(declaration("wf-good")))
                .await
                .expect("a valid declaration must persist"),
            StatusCode::NO_CONTENT
        );
        let Json(read) = workflow_get(
            State(state.clone()),
            Query(WorkflowIdParam {
                id: "wf-good".to_owned(),
            }),
        )
        .await
        .expect("read");
        assert_eq!(
            read,
            Some(declaration("wf-good")),
            "the definition did not survive the devserver round trip"
        );

        let mut invalid = declaration("wf-bad");
        let nodes = invalid["graph"]["nodes"]
            .as_array_mut()
            .expect("nodes array");
        nodes.push(nodes[0].clone());

        let refused = workflow_upsert(State(state.clone()), WireJson(invalid))
            .await
            .into_response();
        assert_eq!(
            refused.status(),
            StatusCode::BAD_REQUEST,
            "a definition the gates refuse is the caller's to fix"
        );
        let text = body_text(refused).await;
        assert!(
            text.contains("DuplicateId at graph/nodes/a"),
            "the refusal must name the violating code AND path, got {text}"
        );

        let Json(missed) = workflow_get(
            State(state.clone()),
            Query(WorkflowIdParam {
                id: "wf-bad".to_owned(),
            }),
        )
        .await
        .expect("read");
        assert!(
            missed.is_none(),
            "a refused definition must leave no row for the engine to trip over"
        );
        let Json(listed) = workflow_list(State(state.clone())).await.expect("list");
        let ids: Vec<&str> = listed.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["wf-good"],
            "only the accepted declaration may be listed"
        );
        assert_eq!(listed[0].name, "name-of-wf-good");
    }

    /// A route whose every column carries a distinct value, so a read-back that
    /// crossed two fields is visible rather than masked by shared content.
    fn route_wire(agent_type: &str, profile_name: &str) -> AgentRouteWire {
        AgentRouteWire {
            agent_type: agent_type.to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: profile_name.to_owned(),
            model: "opus".to_owned(),
            base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
            upstream_command: "claude".to_owned(),
            // "b c" holds an embedded space: a join/split round trip would tear it.
            upstream_args: vec!["-p".to_owned(), "b c".to_owned()],
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            updated_at: 0,
        }
    }

    /// An env element that is a VALUE rather than a NAME is refused by the
    /// devserver for the SAME reason the desktop refuses it: the response body
    /// carries the SHARED door's own rendered error, byte for byte, so the HTTP
    /// shim is proven to add no screen and no second vocabulary of its own. A
    /// status-and-shape check would pass a devserver that grew a private
    /// look-alike refusal and then drifted from the IPC door.
    ///
    /// The valid arm is the positive control: a `routes_set` that refused
    /// everything would fail it, so "refused" alone cannot pass this test.
    #[tokio::test]
    async fn a_route_env_value_is_refused_by_the_same_door_the_desktop_uses() {
        let state = declaration_state().await;
        let profile = state.harness_ts_donor.name.clone();

        assert_eq!(
            routes_set(
                State(state.clone()),
                WireJson(route_wire("enricher", &profile))
            )
            .await
            .expect("a valid route must persist"),
            StatusCode::NO_CONTENT
        );
        let Json(listed) = routes_list(State(state.clone())).await.expect("list");
        assert_eq!(listed.len(), 1, "exactly the declared route");
        assert_eq!(listed[0].agent_type, "enricher");
        assert_eq!(
            listed[0].upstream_args,
            vec!["-p".to_owned(), "b c".to_owned()],
            "argv crossed the wire as a list, never joined and re-split"
        );
        assert!(
            listed[0].updated_at > 0,
            "the repo must restamp, not carry the caller's 0"
        );

        // Name-illegal characters, so nothing here can be read as a variable NAME.
        let pasted = "sk-synthetic/NOT+A+NAME=";
        let mut leaky = route_wire("leaky", &profile);
        leaky.upstream_env_names = vec![pasted.to_owned()];

        // The SHARED door's own verdict on the identical row. It writes nothing
        // (the screen runs ahead of serialization), so it cannot seed the
        // zero-row assertion below.
        let door = state
            .settings
            .routes_set(
                &AgentRouteWire {
                    upstream_env_names: vec![pasted.to_owned()],
                    ..route_wire("leaky", &profile)
                }
                .into_row(&state.harness_ts_donor),
            )
            .await
            .expect_err("the shared door must refuse an env VALUE");

        let refused = routes_set(State(state.clone()), WireJson(leaky))
            .await
            .into_response();
        assert_eq!(
            refused.status(),
            StatusCode::BAD_REQUEST,
            "a malformed declaration is the caller's to fix, never a server fault"
        );
        let text = body_text(refused).await;
        assert_eq!(
            text,
            serde_json::json!({ "error": door.to_string() }).to_string(),
            "the HTTP body must be the SHARED door's error, not a look-alike"
        );
        assert!(
            !text.contains(pasted),
            "the refusal echoed the offending element: {text}"
        );

        let Json(after) = routes_list(State(state.clone())).await.expect("list");
        let keys: Vec<&str> = after.iter().map(|r| r.agent_type.as_str()).collect();
        assert_eq!(
            keys,
            vec!["enricher"],
            "a refused declaration must leave no row"
        );
    }
}
