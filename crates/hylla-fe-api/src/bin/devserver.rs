//! The axum dev server: serves [`hylla_fe_api::router`]'s route table as JSON
//! over a REAL [`SqliteStorage`] core, so Playwright never talks to a
//! binding-less server backed by fixture data alone — that shape yields a
//! silent false PASS.
//!
//! This bin owns only what is the HOST's: the bind address, the corpus and
//! `settings.db` it opens, the dev CORS gate, and `--seed-fixture`. The routes
//! themselves live in the library so every host serves the same table.
//!
//! Binds `127.0.0.1:4952` by default, overridable via `HYLLA_FE_API_ADDR`
//! through `hylla-config` (the
//! sole `std::env` reader in the workspace). `--seed-fixture` ingests a
//! real, small, standalone in-repo Rust crate (`fixtures/e2e-seed`) through
//! the same code-only ingest path `FeApi::ingest_start` uses, so Playwright
//! always has real graph content to assert against rather than an empty
//! store.
//!
//! A declared `data_dir` (`HYLLA_DATA_DIR`) makes this server a workflow host
//! like the desktop app: `settings.db`, `work.db` and `audit.db` open under it
//! and `POST /card_answer` resumes the runs they hold. Undeclared, the route is
//! a 501 naming the key, and nothing under the real data dir is opened.
//!
//! `--project-logged-runs` serves nothing: it projects every run the
//! `settings.db` event log holds and `work.db` lacks through the runtime's own
//! [`WorkProjection`], then exits. A run driven in another process lands on a
//! running server's board exactly this way, which is what the kanban e2e tier
//! watches.
//!
//! `--seed-concepts <path>` writes the concept groups a declared file names
//! through the production submission handler, so a corpus carries concepts
//! without an extraction run dialling a model. See [`concept_seed`] for what
//! that does and does not represent.
//!
//! `--seed-board <path>` writes the board cards and questions a declared file
//! names into the work graph; see [`board_seed`].
//!
//! `--db <path>` opens a persistent on-disk corpus at `path` instead of
//! the default in-memory store (`--db :memory:` is refused: leave `--db` out
//! for the in-memory store), mirroring the Tauri shell's
//! `build_state_from` (`app/src-tauri/src/hylla.rs`) sequence —
//! `create_dir_all` → `open_local` → `configure_embedding_dim` → fully-qualified
//! `Storage::ensure_schema` — so the corpus survives process restarts (no
//! `--db` = unchanged in-memory behavior).

// `#[path]`: a bin crate root resolves modules beside itself, and a sibling
// `src/bin/concept_seed.rs` is auto-discovered by cargo as a SECOND binary.
#[path = "devserver/concept_seed.rs"]
mod concept_seed;

#[path = "devserver/board_seed.rs"]
mod board_seed;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use camino::Utf8PathBuf;
use hylla_config::{Cascade, DataDirs, Resolved, models, resolve_data_dirs};
use hylla_fe_api::card_answer::CardAnswerRunner;
use hylla_fe_api::workflow_start::WorkflowStarter;
use hylla_fe_api::{AuditDb, Author, FeApi, IngestRequest, LiveFeApi, WorkGraph};
use hylla_ingest::ContentRuntimeError;
use hylla_model::ArtifactRef;
use hylla_runtime::work_projection::WorkProjection;
use hylla_settings::{OpenLockBudget, SettingsDb};
use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use hylla_workflow::EventEmitter;

/// Built-in default for [`resolve_addr`] — the pinned FE devserver bind
/// address, overridable by `HYLLA_FE_API_ADDR`.
/// `app/src/lib/hylla/transport.ts` carries the same address as an
/// INDEPENDENTLY COMPILED TS constant with no shared source: nothing but this
/// pin makes the two agree, so changing either alone silently breaks the FE
/// against a live backend.
const DEFAULT_ADDR_TOML: &str = "fe_api_addr = \"127.0.0.1:4952\"\n";

/// The least-specific layer of this process's cascade: the pinned address plus
/// every shipped `hylla-config` definition, the same list the command line and
/// the desktop app load, folded into ONE defaults string.
///
/// Carried as the `Cascade::standard` defaults argument so the environment
/// outranks it by construction.
fn shipped_defaults_toml() -> String {
    format!(
        "{DEFAULT_ADDR_TOML}{}",
        hylla_config::shipped_defaults_document()
    )
}

/// The cascade key naming the data dir, declared as `HYLLA_DATA_DIR`.
const DATA_DIR_KEY: &str = "data_dir";

/// The author of every answer, move and archive this server takes: its caller is the developer's
/// own browser.
const DEVELOPER: &str = "developer";

/// The data dir this server's runs live under, only when the cascade DECLARES one.
///
/// Undeclared resolves to the platform default, which is the developer's real state; a devserver
/// opening that unasked would let a Playwright run write into it.
fn declared_data_dirs(cascade: &Cascade) -> Result<Option<DataDirs>, BoxError> {
    if cascade.resolve_optional::<String>(DATA_DIR_KEY)?.is_none() {
        return Ok(None);
    }
    let dirs = resolve_data_dirs(cascade, None)?;
    std::fs::create_dir_all(dirs.root.path.as_std_path())?;
    Ok(Some(dirs))
}

/// `--settings-db` wins; else the declared data dir's `settings.db`, where the runs an answer
/// resumes keep their gates; else in-memory, which Playwright seeds per test.
///
/// A persistent file opens under the declared `storage.write.*` budget: another
/// process — a second devserver projecting runs, the CLI — may hold it mid-write.
async fn open_settings(dirs: Option<&DataDirs>, cascade: &Cascade) -> Result<SettingsDb, BoxError> {
    let budget = || -> Result<OpenLockBudget, BoxError> {
        Ok(OpenLockBudget::from_declared(
            &hylla_config::resolve_storage_write_contention(cascade)?,
        )?)
    };
    Ok(match (settings_db_path_arg()?, dirs) {
        (Some(path), _) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            tracing::info!(%path, "opening persistent settings.db");
            SettingsDb::open_with_lock_budget(&path, budget()?).await?
        }
        (None, Some(dirs)) => {
            tracing::info!(path = %dirs.settings_db.path, "opening the data dir's settings.db");
            SettingsDb::open_with_lock_budget(&dirs.settings_db.path, budget()?).await?
        }
        (None, None) => SettingsDb::open_in_memory().await?,
    })
}

/// The work graph the board reads. Under a declared data dir it is that dir's `work.db`, the one
/// a resumed run projects into; a `--work-db` naming another file is refused, since the board
/// would never show what an answer resumed.
async fn open_work(dirs: Option<&DataDirs>, cascade: &Cascade) -> Result<WorkGraph, BoxError> {
    Ok(match (work_db_path_arg()?, dirs) {
        (Some(path), Some(dirs)) if path != dirs.work_db().path => {
            return Err(format!(
                "--work-db {path} is not {}, the work.db of the declared {DATA_DIR_KEY}; runs resumed here project into that one",
                dirs.work_db().path
            )
            .into());
        }
        (Some(path), _) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            tracing::info!(%path, "opening persistent work.db");
            WorkGraph::open_at(&path, cascade).await?
        }
        (None, Some(dirs)) => WorkGraph::open(dirs, cascade).await?,
        (None, None) => {
            WorkGraph::from_storage(Arc::new(hylla_work::open_in_memory().await?)).await?
        }
    })
}

/// Selects the one-shot projection mode instead of serving.
const PROJECT_LOGGED_RUNS_FLAG: &str = "--project-logged-runs";

/// The author of every row `--project-logged-runs` writes.
const PROJECTION_AUTHOR: &str = "devserver projection";

/// Projects every run `emitter`'s log holds and `work` lacks at HEAD, returning those run ids.
///
/// A run already on the board is skipped whole: it was projected by whoever drove it, and a
/// second projection would collide with the cards that one created.
async fn project_unprojected_runs(
    work: &WorkGraph,
    settings: &SettingsDb,
    emitter: &EventEmitter,
) -> Result<Vec<String>, BoxError> {
    let projected: BTreeSet<String> =
        hylla_fe_api::work_board::kanban_board(work, settings, None, None)
            .await?
            .runs
            .into_iter()
            .map(|run| run.run_id)
            .collect();
    let logged = emitter.events_after(None, None, None).await?;
    if logged.truncated {
        return Err("the event log read came back truncated with no limit asked; refusing to project a partial log".into());
    }
    let mut seen = BTreeSet::new();
    let fresh: Vec<String> = logged
        .items
        .iter()
        .filter_map(|event| event.run_id.clone())
        .filter(|run| !projected.contains(run) && seen.insert(run.clone()))
        .collect();
    let author = Author::new(PROJECTION_AUTHOR)?;
    for run in &fresh {
        let mut projection = WorkProjection::new(
            WorkGraph::from_storage(work.storage().clone())
                .await?
                .with_lock_policy(work.lock_policy()),
            settings.clone(),
            author.clone(),
            run.clone(),
        );
        // `apply` ignores every other run's events.
        for event in &logged.items {
            projection.apply(event).await?;
        }
    }
    Ok(fresh)
}

/// `--project-logged-runs`: [`project_unprojected_runs`] over the declared stores, then exit.
///
/// Both stores must persist: projecting into an in-memory store that vanishes on exit would
/// report success and change nothing anyone can read.
async fn project_logged_runs(cascade: &Cascade) -> Result<(), BoxError> {
    let dirs = declared_data_dirs(cascade)?;
    if dirs.is_none() && (settings_db_path_arg()?.is_none() || work_db_path_arg()?.is_none()) {
        return Err(format!(
            "{PROJECT_LOGGED_RUNS_FLAG} needs a persistent settings.db and work.db: pass --settings-db and --work-db, or declare {DATA_DIR_KEY} (HYLLA_DATA_DIR)"
        )
        .into());
    }
    let settings = open_settings(dirs.as_ref(), cascade).await?;
    let work = open_work(dirs.as_ref(), cascade).await?;
    let capacity = hylla_config::resolve_workflow_run_bounds(cascade)?
        .emitter_capacity
        .value;
    let emitter = EventEmitter::new(settings.clone(), usize::try_from(capacity)?);
    let runs = project_unprojected_runs(&work, &settings, &emitter).await?;
    tracing::info!(
        count = runs.len(),
        ?runs,
        "projected logged runs into work.db"
    );
    Ok(())
}

/// This binary's top-level error type: `anyhow` is not a dependency of this
/// crate (bin-edge errors here just need to print and exit non-zero), so a
/// boxed `std::error::Error` plays that role instead.
type BoxError = Box<dyn std::error::Error>;

/// Reads `--db <path>`'s value from the raw arg list — no `clap` dep on this
/// crate (a devserver-only concern doesn't earn a workspace dep), mirroring
/// the existing flag-scan style `main` already uses for `--seed-fixture`.
/// Absent flag = `None` = the in-memory default; `--db` with no following
/// value is a loud CLI usage error, never a silent ignore.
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

/// Reads `--settings-db <path>`: opens a persistent `settings.db` at `path`
/// for the trust/harness/prompt HTTP shims. Absent flag = the in-memory
/// default (dropped on exit) — sufficient for Playwright, which seeds every
/// fixture it needs per test. `--settings-db` with no following value is a
/// loud CLI usage error, never a silent ignore (mirrors [`db_path_arg`]).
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

/// `--seed-fixture-dir <dir>`: the tree `--seed-fixture` ingests, relative to the working dir.
/// Without an explicit directory, [`seed_fixture_repo`] resolves the runtime checkout so a
/// retained devserver never reads fixtures from the checkout that compiled it.
fn seed_fixture_dir_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--seed-fixture-dir" {
            let value = args.next().ok_or(
                "--seed-fixture-dir requires a path argument, e.g. --seed-fixture-dir \
                 fixtures/e2e-seed",
            )?;
            let path = std::path::absolute(&value)
                .map_err(|e| format!("--seed-fixture-dir {value}: {e}"))?;
            return Utf8PathBuf::from_path_buf(path)
                .map(Some)
                .map_err(|p| format!("--seed-fixture-dir {}: not UTF-8", p.display()).into());
        }
    }
    Ok(None)
}

/// `--work-db <path>`: the persistent `work.db` the kanban board reads. Absent =
/// an in-memory work graph, empty until something writes to it.
fn work_db_path_arg() -> Result<Option<Utf8PathBuf>, BoxError> {
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--work-db" {
            let value = args
                .next()
                .ok_or("--work-db requires a path argument, e.g. --work-db /path/to/work.db")?;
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
///
/// THE ONE ROUTE to this host's api, ingest seams included. `main` opens four
/// stores and binds a socket, so nothing spelled there is test-reachable and a
/// seam chained there is one whose deletion leaves every suite green; wiring
/// them here puts them inside what the tests below already drive.
fn live_api(
    cascade: &Cascade,
    storage: Arc<dyn Storage>,
    settings: &SettingsDb,
    settings_write: &Arc<tokio::sync::Mutex<()>>,
) -> Result<LiveFeApi, BoxError> {
    let w = hylla_config::resolve_weights_config(cascade)?;
    // The vector mode comes from the SAME cascade the MCP server reads, so one
    // corpus cannot answer exact on one surface and approximate on the other.
    let vector = hylla_config::resolve_vector_search(cascade)?;
    Ok(LiveFeApi::new(storage)
        .with_blend_weights(hylla_search::BlendWeights {
            veracity_weight: w.veracity_weight.value,
            activation_weight: w.activation_weight.value,
            ucb_c: w.ucb_c.value,
            decay_half_life_snapshots: w.decay_half_life_snapshots.value,
            decay_floor: w.decay_floor.value,
            base_scale: w.base_scale.value,
            relevance_half_saturation: w.relevance_half_saturation.value,
            explore_tail_fraction: w.explore_tail_fraction.value,
            retrieve_depth: w.retrieve_depth.value,
        })
        .with_vector_search(vector.mode)
        // The router writes the same settings connection under this lock.
        .with_settings_write_lock(Arc::clone(settings_write))
        .with_language_server_source(Arc::new(settings.clone()))
        .with_artifact_root_sink(Arc::new(settings.clone()))
        .with_artifact_root_source(Arc::new(settings.clone()))
        // The SAME gate the MCP and CLI ingest hosts run: a profile that can no
        // longer serve this artifact refuses before a node is published.
        .with_prompt_profile_gate(Arc::new(hylla_fe_api::SettingsPromptGate::new(
            settings.clone(),
        ))))
}

/// THE ONE ROUTE to this host's router state. It takes the SAME settings lock
/// [`live_api`] gave the api: the router and an ingest write one `settings.db`
/// connection, and a state left on the private lock
/// [`hylla_fe_api::router::RouterState::new`] makes lets the two interleave
/// with no test failing.
async fn router_state(
    api: Arc<dyn FeApi>,
    settings: SettingsDb,
    work: WorkGraph,
    settings_write: Arc<tokio::sync::Mutex<()>>,
) -> Result<hylla_fe_api::router::RouterState, BoxError> {
    Ok(hylla_fe_api::router::RouterState::new(api, settings, work)
        .await?
        .with_settings_write_lock(settings_write))
}

// The corpus index's width comes from the same declaration every server resolves.
use hylla_config::EMBED_CONTENT_ALGO;

/// Opens the devserver corpus DIMENSION-FIRST from the shared `cascade`:
/// `Some(path)` = the persistent `--db` target, `None` = the in-memory default.
///
/// The width resolves from the SAME cascade BEFORE any `create_dir_all` or db
/// open, and is configured on BOTH branches BEFORE `ensure_schema` renders the
/// vector column's DDL (dim is a parameter, never a hardcoded constant) — so a
/// missing/invalid width fails loud before THIS CALL creates or opens the
/// corpus parent directory or file (state from an earlier run is untouched),
/// and an existing corpus reopened at the wrong width fails loud before
/// `node_embeddings` could be rewritten. An ABSENT width opens the corpus
/// without vectors: everything that needs no embedding still serves, and the
/// caller holds [`ContentRuntimeError::CorpusWidthUnresolved`] for what does.
/// The resolved width is returned so the caller mints the content-embedding
/// runtime off the SAME value the index was rendered at.
async fn open_corpus_storage(
    cascade: &Cascade,
    db_path: Option<&Utf8PathBuf>,
) -> Result<(SqliteStorage, Option<Resolved<NonZeroU32>>), BoxError> {
    let embedding_dim = models::resolve_optional_embedding_dim(cascade, EMBED_CONTENT_ALGO)?;
    // Resolved before any path exists, so an incoherent declaration leaves no
    // state behind; the CLI and desktop app may hold the same file.
    let write_contention =
        hylla_storage_sqlite::WriteContention::from(hylla_settings::declared_lock_policy(cascade)?);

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
            // No switch to write-ahead-log mode: the dev server serves fixture
            // files that tests pin by hash, and the switch rewrites the header.
            SqliteStorage::open_local(path.as_std_path()).await?
        }
        None => SqliteStorage::open_in_memory().await?,
    };
    storage.configure_write_contention(write_contention).await?;
    if let Some(dim) = &embedding_dim {
        storage.configure_embedding_dim(dim.value)?;
    }
    // Fully-qualified so this resolves to `Storage::ensure_schema` (the
    // aggregate migration chaining base + FTS5 search + vector DDL), not
    // `SqliteStorage`'s own inherent `ensure_schema` (base tables only) —
    // Rust would otherwise silently prefer the inherent method by name
    // resolution, leaving `/search` unusable against a fresh store. Its DDL
    // is `IF NOT EXISTS`-idempotent, so re-running it against a restarted
    // `--db` file is safe and does not re-ingest or wipe existing rows.
    Storage::ensure_schema(&storage).await?;
    Ok((storage, embedding_dim))
}

/// The small, committed, STANDALONE Rust crate `--seed-fixture` ingests,
/// resolved from the active Hylla workspace. Outside a checkout, declare
/// `--seed-fixture-dir`.
///
/// Standalone is the whole requirement. Ingest is language-server-first and a
/// server reads a COPY of the ingest root alone, so a real workspace member
/// seeds a copy whose manifest inherits keys no workspace supplies and names
/// dependencies no network can fetch; the server never loads a project and the
/// seed only ever runs out its deadline. `fixtures/e2e-seed` carries its own
/// `[workspace]` and no dependency, so the copy resolves standing on its own.
///
/// Not `fixtures/foundation`: that tree is ruled a deliberately-moving target,
/// and a browser tier pinned to it would go red on work that
/// is supposed to move it.
fn seed_fixture_repo() -> Result<Utf8PathBuf, BoxError> {
    let root = hylla_config::source_root::active_workspace_root()?;
    let root = Utf8PathBuf::from_path_buf(root)
        .map_err(|path| format!("Hylla workspace path is not UTF-8: {}", path.display()))?;
    Ok(root.join("fixtures/e2e-seed"))
}

/// The artifact identity `--seed-fixture` ingests the fixture repo under.
///
/// Named for the tree it actually holds: an id naming some other crate makes
/// every scope assertion in the tier read as being about a tree the corpus
/// does not carry.
fn seed_fixture_artifact() -> ArtifactRef {
    ArtifactRef::new("hylla-fixture/e2e-seed", "main")
        .expect("literal artifact_id/branch are non-empty")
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

/// Reads repeatable `--open-folder <dir>`: the folders this devserver treats as
/// open, as the desktop treats the folders a person opened, so a new
/// attachment is refused anywhere else. None declared refuses every one. A
/// flag with no value, or a folder that does not exist, is a loud usage error.
fn open_folder_args() -> Result<hylla_fe_api::attachment_save::OpenFolders, BoxError> {
    let mut folders = Vec::new();
    let mut args = std::env::args();
    while let Some(arg) = args.next() {
        if arg == "--open-folder" {
            folders.push(std::path::PathBuf::from(args.next().ok_or(
                "--open-folder requires a folder argument, e.g. --open-folder /tmp/project",
            )?));
        }
    }
    hylla_fe_api::attachment_save::OpenFolders::new(folders)
        .map_err(|e| format!("--open-folder: {e}").into())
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

/// Ingests [`seed_fixture_repo`] under [`seed_fixture_artifact`] through the
/// same [`FeApi::ingest_start`] path a real FE-driven ingest uses, so
/// `--seed-fixture` proves the exact code path Playwright will exercise.
async fn seed_fixture(api: &dyn FeApi, repo: Utf8PathBuf) -> Result<(), BoxError> {
    if !repo.is_dir() {
        return Err(format!("--seed-fixture: {repo} is not a directory to ingest").into());
    }
    tracing::info!(%repo, "seeding fixture ingest");
    let summary = api
        .ingest_start(IngestRequest {
            repo,
            artifact: seed_fixture_artifact().into(),
            version: "0.0.1".into(),
            // A Rust crate under the shipped prompt set, named as a user would.
            artifact_type: "code".into(),
            prompt_profile: hylla_settings::DEFAULT_PROFILE.as_str().to_owned(),
            ignore: Vec::new(),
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

/// This binary, as the gate every agent it spawns launches.
fn own_gate() -> Result<hylla_fe_api::GateProgram, BoxError> {
    let exe = std::env::current_exe()?;
    let exe = camino::Utf8PathBuf::from_path_buf(exe)
        .map_err(|p| format!("devserver binary path is not UTF-8: {}", p.display()))?;
    Ok(hylla_fe_api::GateProgram::new(exe)?)
}

/// Seeds the shipped defaults this host serves from. Conffile rule: an unedited shipped row
/// moves to a newer shipped declaration, an edited one is kept and named at WARN, so the
/// operator learns a fix exists that their edit is holding back.
async fn seed_shipped(settings: &SettingsDb) -> Result<(), BoxError> {
    hylla_workflow::seed_shipped_defaults(settings).await?;
    let routes = settings.seed_default_agent_routes().await?;
    let agent_types = settings.seed_default_agent_types().await?;
    let start_rows = settings.seed_default_start_rows().await?;
    if let Some(held_back) = start_rows.held_back {
        tracing::warn!("{}", held_back.warning());
    }
    let ingest = settings.seed_default_ingest_declarations().await?;
    let kept = routes.edited_kept.iter().chain(&agent_types.edited_kept);
    let kept = kept.chain(&start_rows.report.edited_kept);
    for row in kept.chain(&ingest.edited_kept) {
        tracing::warn!("{}", hylla_settings::kept_edit_warning(row));
    }
    // Insert-if-absent: an attachment read refuses without a declared limit.
    settings.seed_default_attachment_limits().await?;
    // Insert-if-absent: a marked copy is saved only where its keep is declared.
    settings.seed_default_unsent_upload_keep().await?;
    // Insert-if-absent: a new attachment refuses without a declared folder.
    settings.seed_default_attachment_folder().await?;
    // Insert-if-absent: board embeddings ship off; a person's choice survives.
    settings.seed_default_board_search().await?;
    settings.seed_default_board_catchup().await?;
    settings.seed_default_board_delivery().await?;
    // Insert-if-absent: an edit that leaves out a link to a card is refused without it.
    settings.seed_default_board_settled().await?;
    // Insert-if-absent: older board names that still reach their session.
    settings.seed_default_board_aliases().await?;
    // Insert-if-absent: what the person writes starts addressed to these.
    settings.seed_default_board_recipients().await?;
    // Insert-if-absent: a board view refuses to keep up without it.
    settings.seed_default_board_sync().await?;
    let colours = settings.seed_default_board_column_colours().await?;
    for (column, reason) in colours.skipped {
        tracing::warn!(
            "board column colour {column} not seeded: {reason}; offer the colour again or set the column colour by hand"
        );
    }
    // Insert-if-absent: how long a session stays in the recipient picker.
    settings.seed_default_board_sessions().await?;
    // Insert-if-absent: whether an agent whose work is done ends or is kept.
    settings.seed_default_board_fresh_or_kept().await?;
    // Insert-if-absent: without it a person's move hands no agent its work.
    settings.seed_default_board_queue().await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // First, before logging: a spawned agent's MCP entry launched this binary as its gate, and
    // stdout is that agent's JSON-RPC channel from the first byte.
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let Some(invocation) = hylla_fe_api::gate_invocation(&argv) {
        let served = match invocation {
            Ok(invocation) => hylla_fe_api::serve_gate(invocation).await,
            Err(e) => Err(e),
        };
        if let Err(e) = served {
            eprintln!("hylla gate: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    // A `{hylla}` route names this binary as its agents' server, which it cannot be; starting the
    // HTTP server under an MCP client instead would hold the port until the probe gave up.
    if argv.get(1).is_some_and(|a| a == "serve") {
        eprintln!(
            "hylla devserver: this binary does not serve MCP; declare the route's upstream_command \
             as a `hylla` binary's absolute path"
        );
        std::process::exit(1);
    }

    // Not `?`: `Termination` renders a returned `Err` with `Debug`, which prints
    // the variant name and hides the refusal the operator has to act on.
    if let Err(e) = hylla_fe_api::init_logging(hylla_fe_api::LogBridge::Capture) {
        eprintln!("{e}");
        std::process::exit(1);
    }
    // An embedding key this process lacks is read from a new terminal (card
    // 82aac4a9-1203-46f7-8272-88dd3d0837ad).
    hylla_fe_api::read_keys_from_terminal(
        hylla_config::EnvThenLoginShell::login_shell(),
        hylla_runtime::fork_lock(),
    );

    // ONE cascade for the whole process: the bind address AND the corpus vector
    // width resolve off the identical layer stack, so two independently-built
    // cascades can never disagree after a mid-run env change. Built FIRST, so
    // an invalid `fe_api_addr` now fails before any storage is opened.
    let cascade = Cascade::standard(&shipped_defaults_toml())?;
    // Ahead of the corpus: this mode touches no corpus, so it needs no embeddings declaration.
    if std::env::args().any(|arg| arg == PROJECT_LOGGED_RUNS_FLAG) {
        return project_logged_runs(&cascade).await;
    }
    let addr = resolve_addr(&cascade)?;

    // `--db <path>`: a persistent on-disk corpus surviving restarts, mirroring
    // `app/src-tauri/src/hylla.rs`'s `build_state_from`. No flag = the
    // in-memory default (dropped on process exit). Dimension-first on both
    // branches.
    let (storage, corpus_dim) = open_corpus_storage(&cascade, db_path_arg()?.as_ref()).await?;
    // Same cascade, same width the index was rendered at. Held, never raised:
    // the board serves whatever the declaration's state, and an ingest or a
    // vector search refuses with this reason when it is asked for.
    let content_embedding = match &corpus_dim {
        Some(dim) => hylla_ingest::resolve_content_embedding_runtime(&cascade, dim),
        None => Err(ContentRuntimeError::CorpusWidthUnresolved),
    };
    if let Err(cause) = &content_embedding {
        eprintln!(
            "hylla devserver: embeddings are off: {}. Ingest and vector search refuse until it is fixed; everything else serves.",
            cause.explain()
        );
    }
    let storage: Arc<dyn Storage> = Arc::new(storage);
    // `--seed-concepts` writes through the storage port directly, so the handle
    // is kept before `live_api` consumes it. Parsed here so a flag with no value
    // refuses before any ingest runs.
    let seed_concepts_path = concept_seed::seed_concepts_arg()?;
    let corpus = seed_concepts_path.is_some().then(|| Arc::clone(&storage));

    // Opened before the api so every ingest, the fixture seed included, is
    // checked against the declared language servers.
    let dirs = declared_data_dirs(&cascade)?;
    // Default harness profiles are seeded so the FE harness list is never empty
    // and the router state has its `updated_at` donor.
    let settings = open_settings(dirs.as_ref(), &cascade).await?;
    seed_shipped(&settings).await?;
    // An agent record whose host process is gone is marked lost before this host starts an
    // agent. A failure is logged and never stops the devserver.
    match &dirs {
        Some(dirs) => match settings
            .agent_records_lost_pass(dirs.agent_hosts().path.as_std_path(), None)
            .await
        {
            Ok(pass) if pass.needs_a_look() => tracing::warn!("{pass}"),
            Ok(pass) => tracing::info!("{pass}"),
            Err(e) => {
                tracing::warn!(error = %e, "agent records whose host is gone were not checked");
            }
        },
        None => tracing::info!("no data folder is declared, so no agent record's host is checked"),
    }

    // ONE lock over the ONE settings connection, shared by the router's settings
    // writes and the rows an ingest reads and records.
    let settings_write = Arc::new(tokio::sync::Mutex::new(()));
    let api = live_api(&cascade, storage, &settings, &settings_write)?
        .with_content_embedding(content_embedding);
    // Servers are rooted at a copy under this host's resolved data dir, never
    // at the repository: a server writes into the tree it is rooted at, and
    // ingest must leave the checkout exactly as it found it. Undeclared dirs
    // leave it unset, and an ingest needing a session then refuses by name.
    let api: Arc<dyn FeApi> = Arc::new(match &dirs {
        Some(dirs) => api.with_lsp_workspace_root(dirs.lsp_workspaces().path),
        None => api,
    });

    let seed_dir = seed_fixture_dir_arg()?;
    let seeding = std::env::args().any(|arg| arg == "--seed-fixture");
    if seed_dir.is_some() && !seeding {
        return Err(
            "--seed-fixture-dir names what --seed-fixture ingests; pass --seed-fixture \
                    too, or drop it"
                .into(),
        );
    }
    if seeding {
        // Refused here rather than deep in ingest: the seed is Rust, ingest is
        // language-server-first, and a server is rooted at a copy under the
        // data dir so it never writes into the checkout it reads. Undeclared,
        // the ingest below refuses anyway — naming the flag at the flag is
        // what makes it actionable.
        if dirs.is_none() {
            return Err(format!(
                "--seed-fixture ingests Rust, which needs a language server rooted outside the \
                 checkout; declare {DATA_DIR_KEY} (HYLLA_DATA_DIR) so one has somewhere to live"
            )
            .into());
        }
        let seed_dir = match seed_dir {
            Some(path) => path,
            None => seed_fixture_repo()?,
        };
        seed_fixture(api.as_ref(), seed_dir).await?;
    }

    // After the ingest: a concept is expressed BY nodes, so its members must
    // already be live.
    if let (Some(path), Some(corpus)) = (seed_concepts_path.as_ref(), corpus.as_ref()) {
        concept_seed::seed_concepts(corpus.as_ref(), path).await?;
    }

    // Every item written through this host stores its writer's id.
    let work = open_work(dirs.as_ref(), &cascade)
        .await?
        .with_author_ids(settings.clone());
    if let Some(path) = board_seed::seed_board_arg()? {
        board_seed::seed_board(&work, &settings, &path).await?;
    }

    let state = router_state(api, settings.clone(), work, settings_write)
        .await?
        .with_open_folders(open_folder_args()?)
        .with_board_person(Author::new(DEVELOPER)?)
        .with_board_cascade(cascade.clone());
    // The run bounds are NOT required here: the runner refuses an answer naming whichever is
    // undeclared, so a devserver serving only the board still starts.
    let state = match dirs {
        Some(dirs) => {
            let audit = AuditDb::open(
                &dirs.audit_db().path,
                hylla_settings::declared_lock_policy(&cascade)?,
            )
            .await?;
            let gate = own_gate()?;
            let starter = WorkflowStarter::new(
                settings.clone(),
                audit.clone(),
                dirs.clone(),
                cascade.clone(),
                Author::new(DEVELOPER)?,
                gate.clone(),
            );
            let sessions = dirs.board_sessions().path.into_std_path_buf();
            let recovery = hylla_recovery::Store::open(
                dirs.root.path.as_std_path().join("drafts"),
                hylla_recovery::unprotected,
            )?;
            // Each browser context of an e2e run names its own session
            // (`app/tests/e2e/recovery-session.ts`), so specs running at once
            // never share a box such as `new-card`.
            let recovery_sessions = dirs.root.path.as_std_path().join("drafts-sessions");
            let runner = CardAnswerRunner::open(
                settings,
                audit,
                dirs,
                cascade,
                Author::new(DEVELOPER)?,
                gate,
            )
            .await?;
            state
                .with_card_answer(runner)
                .with_workflow_start(starter)
                .with_board_sessions(sessions)
                // E2e specs hold many offered names with no serve each.
                .with_test_name_holds()
                .with_recovery(recovery)
                .with_recovery_sessions(recovery_sessions)
        }
        None => {
            let why = format!(
                "this devserver declares no {DATA_DIR_KEY} (HYLLA_DATA_DIR), so no run's stores are open"
            );
            state
                .without_card_answer(format!("{why} for an answer to resume"))
                .without_workflow_start(format!("{why} for a run to start in"))
        }
    };
    let app = hylla_fe_api::router::router(state)
        // TERMINAL call: a layer covers only what was registered before it, so
        // anything chained after this line would escape the gate.
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(allow_origin_args()?),
            dev_cors,
        ));

    tracing::info!(%addr, "hylla-fe-api devserver listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Host-owned behaviour only: config/cascade resolution, corpus bootstrap,
    //! and the dev CORS gate. Route and wire-mapping cover lives with the route
    //! table in `hylla_fe_api::router`.

    use super::*;
    use hylla_fe_api::SearchRequest;
    use hylla_model::{Page, Scope};

    /// Formatted subscriber output, readable after the subscriber is done with it.
    #[derive(Clone, Default)]
    struct CaptureWriter(Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .expect("capture buffer")
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl tracing_subscriber::fmt::MakeWriter<'_> for CaptureWriter {
        type Writer = Self;

        fn make_writer(&self) -> Self::Writer {
            self.clone()
        }
    }

    /// This host declares the board's queue as it declares its sessions, so a person's
    /// move here hands work over as it does on every other host, and a person's own
    /// declaration outlives a restart. The control is a store this host never seeded.
    #[tokio::test]
    async fn the_startup_seed_declares_the_boards_sessions_and_queue() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        assert_eq!(settings.board_queue().await.expect("read"), None, "control");
        seed_shipped(&settings).await.expect("first start");
        assert!(settings.board_sessions().await.expect("read").is_some());
        let mut queue = settings
            .board_queue()
            .await
            .expect("read")
            .expect("declared");
        queue.quiet_seconds += 60;
        settings
            .setting_set("board.queue", &serde_json::to_value(&queue).expect("json"))
            .await
            .expect("the person's edit");
        seed_shipped(&settings).await.expect("restart");
        assert_eq!(settings.board_queue().await.expect("read"), Some(queue));
    }

    /// A restart over a kept language-server edit, a kept route edit and a kept agent-type edit
    /// names each at WARN, with the command that takes the default.
    #[tokio::test]
    async fn the_startup_seed_warns_on_every_kept_edit() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        seed_shipped(&settings).await.expect("first start");
        settings
            .lsp_set(&hylla_settings::LspServer {
                language: "rust".into(),
                command: "rust-analyzer".into(),
                args: vec![],
                root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
                install_hint: None,
            })
            .await
            .expect("edit rust");
        let mut route = settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .expect("the enrichment route ships");
        route.model = "my-own-model".into();
        settings.routes_set(&route).await.expect("edit route");
        let orch = settings
            .agent_type_get_by_name("orch")
            .await
            .expect("read")
            .expect("the orch agent type ships");
        let mut edited = orch.declaration.clone();
        edited.skills = vec!["my-own-skill".into()];
        settings
            .agent_type_upsert(Some(&orch.id), &edited.stated())
            .await
            .expect("edit agent type");
        let orch_kept = hylla_settings::shipped_row_id("agent_types", &orch.id);

        let capture = CaptureWriter::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(capture.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .finish();
        // Thread-scoped: `#[tokio::test]` polls on this thread, and no parallel test sees it.
        let _default = tracing::subscriber::set_default(subscriber);
        seed_shipped(&settings).await.expect("restart");

        let text = String::from_utf8(capture.0.lock().expect("capture").clone()).expect("utf8");
        for id in [
            "lsp_servers/rust",
            "agent_routes/enrichment",
            orch_kept.as_str(),
        ] {
            let line = hylla_settings::kept_edit_warning(id);
            assert!(
                text.lines()
                    .any(|l| l.contains("WARN") && l.contains(&line)),
                "{id} not warned: {text}"
            );
        }
    }

    /// THIS HOST'S WIRING, not the seams' behaviour. Each seam is proven in
    /// `hylla_fe_api::api`; what no test could see is whether THIS host hands
    /// them to the api at all. Every seam, because an e2e tier catching one
    /// indirectly is not a cargo-level lock.
    ///
    /// What each absence costs: no gate publishes graphs a later enrichment
    /// refuses node by node; no language-server source leaves every language
    /// undeclared, so no cross-file edge comes from a server; no artifact-root
    /// sink leaves every GDD disk leg on a freshly ingested artifact refusing;
    /// no artifact-root source refuses every node's source read.
    ///
    /// Driven through [`live_api`], the host's ONLY route to an api, so a
    /// deletion reddens this whether it is inside that function or is `main`
    /// reaching around it.
    ///
    /// The control is an api built WITHOUT the wiring, which must carry none of
    /// them — without it accessors answering `Some` unconditionally would
    /// pass.
    #[tokio::test]
    async fn the_devserver_wires_every_seam_onto_its_api() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let storage: Arc<dyn Storage> =
            Arc::new(SqliteStorage::open_in_memory().await.expect("open"));

        let bare = LiveFeApi::new(Arc::clone(&storage));
        assert!(
            bare.prompt_profile_gate().is_none()
                && bare.language_server_source().is_none()
                && bare.artifact_root_sink().is_none()
                && bare.artifact_root_source().is_none(),
            "an unwired api already carries a seam, so the assertions below prove nothing"
        );

        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let wired = live_api(&weights_cascade(""), storage, &settings, &lock)
            .expect("the shipped cascade resolves");
        assert!(
            wired.prompt_profile_gate().is_some(),
            "this host starts ingests with no profile gate"
        );
        assert!(
            wired.language_server_source().is_some(),
            "this host starts ingests with no declared language servers"
        );
        assert!(
            wired.artifact_root_sink().is_some(),
            "this host ingests artifacts no GDD leg can then edit"
        );
        assert!(
            wired.artifact_root_source().is_some(),
            "this host finds no node's source file"
        );
    }

    /// The api's ingest and the router write ONE `settings.db` connection, so
    /// both must hold the SAME lock. Driven through [`live_api`] and
    /// [`router_state`], this host's only routes to each, so dropping either
    /// share reddens this.
    ///
    /// The controls are an api and a state built without the share: neither may
    /// already hold the host's lock, or the pointer checks below prove nothing.
    #[tokio::test]
    async fn the_devserver_shares_one_settings_lock_between_api_and_router() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed the state's donor row");
        let storage: Arc<dyn Storage> =
            Arc::new(SqliteStorage::open_in_memory().await.expect("open"));
        let work = || async {
            WorkGraph::from_storage(Arc::new(hylla_work::open_in_memory().await.expect("open")))
                .await
                .expect("work schema")
        };
        let lock = Arc::new(tokio::sync::Mutex::new(()));

        let bare_api = LiveFeApi::new(Arc::clone(&storage));
        assert!(
            bare_api.settings_write_lock().is_none(),
            "control: an unwired api holds a lock"
        );
        let bare_state = hylla_fe_api::router::RouterState::new(
            Arc::new(bare_api),
            settings.clone(),
            work().await,
        )
        .await
        .expect("state");
        assert!(
            !Arc::ptr_eq(bare_state.settings_write_lock(), &lock),
            "control: an unwired state already holds the host's lock"
        );

        let api = live_api(&weights_cascade(""), storage, &settings, &lock)
            .expect("the shipped cascade resolves");
        assert!(
            api.settings_write_lock()
                .is_some_and(|held| Arc::ptr_eq(held, &lock)),
            "this host's ingest records settings rows without the host's lock"
        );
        let state = router_state(Arc::new(api), settings, work().await, Arc::clone(&lock))
            .await
            .expect("state");
        assert!(
            Arc::ptr_eq(state.settings_write_lock(), &lock),
            "this host's router writes settings under a lock its ingest does not share"
        );
    }

    // --- --project-logged-runs ------------------------------------------------

    /// A logged run lands on the board in the columns its events declare, and a
    /// second pass projects nothing: the run is already there, and re-projecting
    /// it would collide with its own cards.
    #[tokio::test]
    async fn logged_run_is_projected_once_into_its_declared_columns() {
        use hylla_workflow::EventName;

        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let emitter = EventEmitter::new(settings.clone(), 16);
        let work =
            WorkGraph::from_storage(Arc::new(hylla_work::open_in_memory().await.expect("open")))
                .await
                .expect("work schema");
        for (name, step) in [
            (EventName::RunStarted, None),
            (EventName::StepStarted, Some("s0")),
            (EventName::StepCompleted, Some("s0")),
            (EventName::HumanGateWaiting, Some("gate")),
        ] {
            emitter
                .emit(
                    name,
                    Some("run/1".into()),
                    Some("wf-e2e".into()),
                    step.map(Into::into),
                    serde_json::json!({}),
                )
                .await
                .expect("emit");
        }

        let first = project_unprojected_runs(&work, &settings, &emitter)
            .await
            .expect("project");
        assert_eq!(first, ["run/1"]);
        let placed = |board: hylla_fe_api::KanbanBoard| -> Vec<(String, String, String)> {
            board
                .cards
                .into_iter()
                .map(|c| (c.run_id, c.step_key, c.column))
                .collect()
        };
        let expected = [
            ("run/1".into(), "gate".into(), "waiting_on_human".into()),
            ("run/1".into(), "s0".into(), "done".into()),
        ];
        assert_eq!(
            placed(
                hylla_fe_api::work_board::kanban_board(&work, &settings, None, None)
                    .await
                    .expect("board")
            ),
            expected
        );

        let again = project_unprojected_runs(&work, &settings, &emitter)
            .await
            .expect("second pass");
        assert!(again.is_empty(), "already projected: {again:?}");
        assert_eq!(
            placed(
                hylla_fe_api::work_board::kanban_board(&work, &settings, None, None)
                    .await
                    .expect("board")
            ),
            expected
        );
    }

    // --- dimension-first bootstrap off ONE injected cascade -----------------

    /// An EXPLICIT cascade (no process env read or mutated) for the injected
    /// bootstrap tests; always carries the pinned default bind address so
    /// [`resolve_addr`] is exercised off the same stack, plus the shipped
    /// write-contention definition every corpus open resolves.
    fn explicit_cascade(extra: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("write contention definition"),
        );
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

    /// Every shipped definition the command line's serve loads, this server
    /// loads too, key for key: a card edit sized by `work.limits` once failed
    /// here with a missing key while the serve and the desktop had it.
    #[test]
    fn every_shipped_definition_the_serve_loads_is_loaded_here() {
        let cascade = Cascade::standard(&shipped_defaults_toml()).expect("the production defaults");
        for toml in hylla_config::SHIPPED_DEFAULTS_TOML {
            let layer = hylla_config::Layer::defaults(toml).expect("a shipped definition");
            for key in layer.keys() {
                cascade
                    .resolve_raw(key)
                    .unwrap_or_else(|e| panic!("the devserver lacks {key}: {e}"));
            }
        }
        hylla_config::resolve_work_limits(&cascade).expect("a card edit's limits resolve");
    }

    /// An ingest this server serves plans a request off the SHIPPED definition
    /// when the operator declares no bound: the production defaults layer is the
    /// only batch source in the stack, and the resolver compiles no fallback.
    #[test]
    fn shipped_defaults_resolve_a_batch_bound_with_no_declaration() {
        assert_batch_env_unset();
        let mut cascade =
            Cascade::standard(&shipped_defaults_toml()).expect("the production defaults");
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

    /// Precedence is the contract: the definition sits UNDER a declaring row,
    /// so a declared bound wins and still names the row that declared it.
    #[test]
    fn a_declared_batch_bound_outranks_the_shipped_definition() {
        assert_batch_env_unset();
        let mut cascade =
            Cascade::standard(&shipped_defaults_toml()).expect("the production defaults");
        cascade.push(
            hylla_config::settings_row_layer([(
                hylla_config::EMBED_BATCH_ROW.to_owned(),
                serde_json::json!({"max_batch_tokens": 7}),
            )])
            .expect("a batch row"),
        );
        let resolved: Resolved<i64> = cascade
            .resolve("embeddings.batch.max_batch_tokens")
            .expect("a declared bound resolves");
        assert_eq!(resolved.value, 7);
        assert_eq!(
            resolved.provenance,
            hylla_config::Provenance::Settings(hylla_config::EMBED_BATCH_ROW.into())
        );
    }

    /// One retracted node (veracity 0.0) carrying a unique FTS term.
    async fn retracted_corpus(term: &str) -> Arc<dyn Storage> {
        use hylla_model::{ChangeSet, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    version: SnapshotWindow::open(Snapshot::new(1)),
                    enrichment: None,
                    position: None,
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
        let query = || SearchRequest {
            query: term.to_string(),
            ..Default::default()
        };
        let score = |page: Page<hylla_search::RankedHit>| {
            assert_eq!(page.items.len(), 1, "fixture must yield exactly one hit");
            page.items[0].hit.score
        };

        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let shipped = live_api(&weights_cascade(""), storage.clone(), &settings, &lock)
            .expect("shipped weights");
        assert_eq!(
            score(shipped.search(query()).await.expect("search").page),
            0.0,
            "control: the shipped veracity_weight fully suppresses a retracted node"
        );

        let declared = live_api(
            &weights_cascade("[weights]\nveracity_weight = 0.0\n"),
            storage,
            &settings,
            &lock,
        )
        .expect("declared weights");
        assert_ne!(
            score(declared.search(query()).await.expect("search").page),
            0.0,
            "declared veracity_weight = 0.0 must reach ranking, not the compiled default"
        );
    }

    /// The shared cascade resolves the pinned default bind address; an invalid
    /// value is a loud parse failure (surfaced BEFORE storage opens).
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

    const STORAGE_WRITE_ENV_NAMES: [&str; 4] = [
        "HYLLA_STORAGE__WRITE__BUSY_TIMEOUT_MS",
        "HYLLA_STORAGE__WRITE__MAX_ATTEMPTS",
        "HYLLA_STORAGE__WRITE__BASE_BACKOFF_MS",
        "HYLLA_STORAGE__WRITE__MAX_BACKOFF_MS",
    ];

    /// The production defaults stack carries the shipped `storage.write.*`
    /// definition to the store the server writes through.
    #[tokio::test]
    async fn the_production_stack_latches_the_shipped_write_contention_definition() {
        for name in STORAGE_WRITE_ENV_NAMES {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
        let mut cascade =
            Cascade::standard(&shipped_defaults_toml()).expect("the production defaults");
        cascade.push(
            hylla_config::Layer::defaults(
                "[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n",
            )
            .expect("width"),
        );
        let (storage, _) = open_corpus_storage(&cascade, None)
            .await
            .expect("in-memory open");

        let mut shipped = Cascade::new();
        shipped.push(
            hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("definition"),
        );
        let definition = hylla_config::resolve_storage_write_contention(&shipped).expect("resolve");
        assert_eq!(
            storage.write_contention(),
            Some(
                hylla_storage_sqlite::WriteContention::from_millis(
                    definition.busy_timeout_ms.value,
                    definition.max_attempts.value,
                    definition.base_backoff_ms.value,
                    definition.max_backoff_ms.value,
                )
                .expect("coherent definition")
            )
        );
    }

    /// A declared policy outranks the definition and is what the store latches.
    #[tokio::test]
    async fn a_declared_write_contention_policy_reaches_the_store() {
        let mut cascade =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n");
        cascade.push(
            hylla_config::Layer::defaults(
                "[storage.write]\nbusy_timeout_ms = 1234\nmax_attempts = 3\nbase_backoff_ms = 7\nmax_backoff_ms = 70\n",
            )
            .expect("operator override"),
        );
        let (storage, _) = open_corpus_storage(&cascade, None)
            .await
            .expect("in-memory open");
        assert_eq!(
            storage.write_contention(),
            Some(hylla_storage_sqlite::WriteContention::from_millis(1234, 3, 7, 70).unwrap())
        );
    }

    /// An incoherent policy refuses before the `--db` path exists.
    #[tokio::test]
    async fn an_invalid_write_contention_policy_refuses_before_the_corpus_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("nested").join("db.sqlite3"))
            .expect("utf8 tempdir");
        let mut cascade =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n");
        cascade.push(
            hylla_config::Layer::defaults("[storage.write]\nmax_attempts = 0\n")
                .expect("operator override"),
        );
        let err = match open_corpus_storage(&cascade, Some(&db_path)).await {
            Err(err) => err,
            Ok(_) => panic!("zero attempts is not a policy"),
        };
        assert!(
            matches!(
                err.downcast_ref::<hylla_config::ConfigError>(),
                Some(hylla_config::ConfigError::InvalidCap { key, .. })
                    if key == "storage.write.max_attempts"
            ),
            "typed refusal naming the key, got {err}"
        );
        assert!(
            !db_path.parent().expect("has parent").exists(),
            "no corpus parent directory was created"
        );
    }

    /// `--db :memory:` fails loudly instead of opening two empty databases.
    #[tokio::test]
    async fn a_memory_db_argument_is_refused() {
        let cascade =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n");
        let err = match open_corpus_storage(&cascade, Some(&Utf8PathBuf::from(":memory:"))).await {
            Err(err) => err,
            Ok(_) => panic!("`:memory:` opened as a file"),
        };
        assert!(
            matches!(
                err.downcast_ref::<hylla_storage_sqlite::SqliteError>(),
                Some(hylla_storage_sqlite::SqliteError::MemoryNameIsNoFile)
            ),
            "typed refusal naming open_in_memory, got {err}"
        );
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
            dim.expect("a declared width").value,
            NonZeroU32::new(8).unwrap(),
            "the returned width must be the one the index was rendered at"
        );
    }

    /// No `models.embed_content` key still opens the corpus, without vectors,
    /// so everything that needs no embedding serves; no width comes back for
    /// the caller to mint a runtime at.
    #[tokio::test]
    async fn absent_declaration_opens_the_corpus_without_vectors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("nested").join("db.sqlite3"))
            .expect("utf8 tempdir");

        let (storage, dim) = match open_corpus_storage(&explicit_cascade(""), Some(&db_path)).await
        {
            Ok(opened) => opened,
            Err(err) => panic!("a missing embedding declaration must still open: {err}"),
        };
        assert!(dim.is_none(), "no width was declared");
        assert!(
            Storage::vector(&storage).is_none(),
            "no width backs no vector index"
        );
        assert!(db_path.exists(), "the corpus file is opened");
    }

    /// A configured model with NO width fails LOUD (typed `MissingEmbeddingDim`)
    /// BEFORE the `--db` parent directory or file is created.
    #[tokio::test]
    async fn missing_width_fails_before_creating_the_db_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = Utf8PathBuf::from_path_buf(dir.path().join("nested").join("db.sqlite3"))
            .expect("utf8 tempdir");
        let cascade = explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\n");

        // `SqliteStorage` is not `Debug`, so match rather than `expect_err`.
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
    /// of the ONE statement that obtains the route table, so nothing can be
    /// registered after it whatever the registration is called — axum applies a
    /// layer only to what exists when `layer` runs, and its registration entry
    /// points cannot be enumerated closed. The library returns `Router<()>`, so
    /// this statement is the only place a host could chain a route past the gate.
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
            0,
            "the host must not construct a router of its own; routes live in the library"
        );
        assert_eq!(
            prod.matches("router::router(").count(),
            1,
            "exactly ONE route-table acquisition may exist in production bytes"
        );

        let start = prod
            .find("router::router(")
            .expect("route-table acquisition");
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
}
