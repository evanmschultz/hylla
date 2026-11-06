//! Hylla FE seam grafted onto the vendored terminal shell.
//!
//! Thin `#[tauri::command]` wrappers over `Arc<dyn hylla_fe_api::FeApi>` — the
//! same port `hylla-fe-api`'s axum devserver (the Playwright e2e target)
//! exposes over HTTP/SSE. Both front ends hold ONE `Arc<dyn FeApi>` built once
//! at startup over a real, on-disk `SqliteStorage`; neither opens
//! a second path to `hylla_storage`.
//!
//! Each command is a one-liner over a plain `*_impl` fn taking `&HyllaState`
//! (not `tauri::State`) — `tauri::State`'s inner field has no public ctor
//! outside a live `tauri::App`, so plain-fn bodies stay unit-testable against a
//! real `FeApi` without booting Tauri. Registered from `run()` via an additive
//! `.manage()` + `generate_handler!` block, so the vendored modules stay as
//! upstream wrote them.

use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{models, resolve_data_dirs, Cascade, Layer};
use hylla_fe_api::card_answer::CardAnswerRunner;
use hylla_fe_api::workflow_start::WorkflowStarter;
use hylla_fe_api::{
    resolve_content_embedding_runtime, ArtifactSummary, AuditDb, Author, CardAnswerOutcome,
    CardAnswerRequest, EnrichmentCoverage, FeApi, FeError, GraphView, GraphViewQuery,
    IngestChoices, IngestRequest, IngestSummary, IngestTypeDefaultRequest, LiveFeApi, NodeDetail,
    SearchRequest, WorkGraph, WorkflowStartOutcome, WorkflowStartRequest, EMBED_CONTENT_ALGO,
};
use hylla_model::{ArtifactRef, NodeId, Page, Scope, SearchHit};
use hylla_search::analytics::GraphStats;
use hylla_settings::{HarnessProfile, SettingsDb, SettingsError};
use hylla_storage::{GraphHead, Storage};
use hylla_storage_sqlite::SqliteStorage;
use tauri::State;

use crate::desktop_settings::chain;
use crate::modules::workspace::WorkspaceRegistry;

/// A store under the data root refused to open. The operator can only act on
/// a refusal that names the file.
#[derive(Debug)]
pub struct StoreOpenError {
    path: Utf8PathBuf,
    source: Box<dyn std::error::Error>,
}

impl StoreOpenError {
    fn at(path: &Utf8Path, source: impl Into<Box<dyn std::error::Error>>) -> Self {
        Self {
            path: path.to_owned(),
            source: source.into(),
        }
    }
}

impl std::fmt::Display for StoreOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.source.downcast_ref::<SettingsError>() {
            // Down-migration or reset would destroy what the newer build wrote.
            Some(SettingsError::UnsupportedSchemaVersion { found, supported }) => write!(
                f,
                "{} was written by a newer Hylla build: its schema version {found} is newer than this build's supported version {supported}. Run the newer build; this build never migrates the file down or resets it.",
                self.path
            ),
            _ => write!(
                f,
                "{} could not be opened: {}",
                self.path,
                chain(&*self.source)
            ),
        }
    }
}

impl std::error::Error for StoreOpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// A stored row the launch cannot read, refused with the steps every host
/// gives for one.
#[derive(Debug)]
pub struct BrokenRow(hylla_settings::BrokenRow);

impl std::fmt::Display for BrokenRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Hylla did not start.\n\n{}",
            self.0.refusal("Open Hylla again.")
        )
    }
}

impl std::error::Error for BrokenRow {}

/// `error` as a [`BrokenRow`] when it is one stored row that does not read,
/// else unchanged.
fn broken_row(root: &Utf8Path, error: SettingsError) -> Box<dyn std::error::Error> {
    match hylla_settings::BrokenRow::from_error(root, &error) {
        Some(row) => Box::new(BrokenRow(row)),
        None => Box::new(error),
    }
}

/// Why the desktop's own state did not construct at launch.
#[derive(Debug)]
pub struct StartupError(Box<dyn std::error::Error>);

impl std::fmt::Display for StartupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(row) = self.0.downcast_ref::<BrokenRow>() {
            return write!(f, "{row}");
        }
        match self.0.downcast_ref::<StoreOpenError>() {
            Some(store) => write!(f, "Hylla could not start: {store}"),
            None => write!(f, "Hylla could not start: {}", chain(&*self.0)),
        }
    }
}

impl std::error::Error for StartupError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

/// Tauri-managed Hylla state: one shared `Arc<dyn FeApi>` plus the open
/// `settings.db` handle, `manage()`d once at startup and injected into every
/// Hylla command via `tauri::State`.
pub struct HyllaState {
    api: Arc<dyn FeApi>,
    // A response can disappear while SQLite still owns its connection turn.
    picker_reads: Arc<tokio::sync::Semaphore>,
    graph_requests: GraphRequests,
    #[cfg(test)]
    picker_workers_created: std::sync::atomic::AtomicUsize,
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
    /// `<set>/<key>` of every seeded row the startup seed kept as the user's edit over a
    /// different shipped default. Held so the launch can log them once its logger exists: the
    /// seed runs before any log backend is installed, and a line logged then is lost.
    kept_edits: Vec<String>,
    /// The work graph at the resolved `work.db`; the kanban board reads it.
    work: WorkGraph,
    /// The cascade this app opened its stores under; board search resolves
    /// the board embedding model and the ranking weights from it.
    cascade: Cascade,
    /// The desktop hosts the runner: a developer's answer on a card resumes the run waiting on
    /// it here.
    card_answer: CardAnswerRunner,
    /// The desktop hosts the starter too: the developer begins a declared run here, presenting a
    /// capability minted on the CLI.
    workflow_start: WorkflowStarter,
    /// Verified attachment bytes while a reader asks for them in parts.
    part_reads: crate::attachments::PartReads,
    /// New attachments arriving in parts, from this window or the phone.
    uploads: hylla_fe_api::attachment_save::Uploads,
    /// Where each live session holds its board name, so a connected session
    /// is never taken off the board.
    board_sessions: std::path::PathBuf,
}

impl HyllaState {
    /// Borrows the runner a card answer resumes through.
    pub(crate) fn card_answer(&self) -> &CardAnswerRunner {
        &self.card_answer
    }

    /// Borrows the starter a declared run begins through.
    pub(crate) fn workflow_start(&self) -> &WorkflowStarter {
        &self.workflow_start
    }

    /// The attachment reads being served in parts.
    pub(crate) fn part_reads(&self) -> &crate::attachments::PartReads {
        &self.part_reads
    }

    /// The new attachments being received in parts.
    pub(crate) fn uploads(&self) -> &hylla_fe_api::attachment_save::Uploads {
        &self.uploads
    }

    /// Borrows the work graph the kanban board is read from.
    pub(crate) fn work(&self) -> &WorkGraph {
        &self.work
    }

    /// Where each live session holds its board name.
    pub(crate) fn board_sessions(&self) -> &std::path::Path {
        &self.board_sessions
    }

    /// Borrows the cascade this app's stores were opened under.
    pub(crate) fn cascade(&self) -> &Cascade {
        &self.cascade
    }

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

    /// The rows the startup seed kept as the user's edit, as `<set>/<key>`.
    pub(crate) fn kept_edits(&self) -> &[String] {
        &self.kept_edits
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

#[derive(Clone, Copy, Debug)]
enum PickerRead {
    Graph,
    Stats,
    Coverage,
}

impl PickerRead {
    #[cfg(feature = "wdio")]
    fn diagnostic_label(self) -> &'static str {
        match self {
            Self::Graph => "view",
            Self::Stats => "stats",
            Self::Coverage => "coverage",
        }
    }
}

async fn picker_read<T, F, Fut>(state: &HyllaState, route: PickerRead, read: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Arc<dyn FeApi>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, FeError>> + Send + 'static,
{
    #[cfg(feature = "wdio")]
    {
        let (result, phases) = hylla_fe_api::graph_diagnostics::collect_route(
            route.diagnostic_label(),
            picker_read_inner(state, read),
        )
        .await;
        hylla_fe_api::graph_diagnostics::append_collected(phases);
        result
    }
    #[cfg(not(feature = "wdio"))]
    {
        let _ = route;
        picker_read_inner(state, read).await
    }
}

async fn picker_read_inner<T, F, Fut>(state: &HyllaState, read: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(Arc<dyn FeApi>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, FeError>> + Send + 'static,
{
    #[cfg(feature = "wdio")]
    let diagnostic_started = std::time::Instant::now();
    #[cfg(feature = "wdio")]
    hylla_fe_api::graph_diagnostics::record_elapsed("picker_read_entry", 0, 0, 0, 0);
    // Wait in the caller, so cancelling a queued request creates no worker.
    let permit = Arc::clone(&state.picker_reads)
        .acquire_owned()
        .await
        .map_err(|error| format!("Native picker admission failed: {error}"))?;
    #[cfg(feature = "wdio")]
    hylla_fe_api::graph_diagnostics::record("picker_read_acquired", diagnostic_started, 0, 0, 0);
    let api = Arc::clone(&state.api);
    // Only the admitted worker can outlive its response. It retains the turn
    // until all of the API's reads finish, not merely its first blocking chunk.
    #[cfg(feature = "wdio")]
    let diagnostic_context = hylla_fe_api::graph_diagnostics::context();
    let worker = tokio::spawn({
        // Count creation synchronously: a worker need not have been polled yet.
        #[cfg(test)]
        state
            .picker_workers_created
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        async move {
            let _permit = permit;
            #[cfg(feature = "wdio")]
            {
                hylla_fe_api::graph_diagnostics::collect_context(diagnostic_context, read(api))
                    .await
            }
            #[cfg(not(feature = "wdio"))]
            {
                read(api).await
            }
        }
    });
    let result = worker
        .await
        .map_err(|error| format!("Native picker worker failed: {error}"))?;
    #[cfg(feature = "wdio")]
    let result = {
        let (result, phases) = result;
        hylla_fe_api::graph_diagnostics::append_collected(phases);
        result
    };
    #[cfg(feature = "wdio")]
    hylla_fe_api::graph_diagnostics::record("picker_read_return", diagnostic_started, 0, 0, 0);
    result.map_err(to_wire_err)
}

#[derive(Default, Clone)]
struct GraphRequests(Arc<std::sync::Mutex<std::collections::HashMap<String, GraphRequest>>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GraphReadOwner {
    Window(String),
    Remote(u64),
    #[cfg(test)]
    Test,
}

struct GraphRequest {
    context: hylla_storage::ReadContext,
    owner: GraphReadOwner,
    deadline: std::time::Instant,
    timer_done: tokio::sync::watch::Sender<bool>,
    started: bool,
}

impl GraphRequests {
    fn register_owned(
        &self,
        id: String,
        owner: GraphReadOwner,
        lease: std::time::Duration,
    ) -> Result<(), String> {
        if id.trim().is_empty() {
            return Err("Graph request id must not be empty".into());
        }
        let now = std::time::Instant::now();
        let deadline = now
            .checked_add(lease)
            .filter(|_| !lease.is_zero())
            .ok_or("Graph registration lease must be positive and representable")?;
        let mut requests = self
            .0
            .lock()
            .map_err(|_| "Graph request registry poisoned")?;
        if let Some(request) = requests.get(&id) {
            if request.owner != owner {
                return Err("Graph request belongs to another caller".into());
            }
            // A retry recovers the acknowledgement, not a new context or lease.
            if request.started || request.deadline > now {
                return Ok(());
            }
            requests.remove(&id);
        }
        let (timer_done, mut done) = tokio::sync::watch::channel(false);
        requests.insert(
            id.clone(),
            GraphRequest {
                context: hylla_storage::ReadContext::default(),
                owner,
                deadline,
                timer_done,
                started: false,
            },
        );
        let registry = Arc::downgrade(&self.0);
        // There is one timer per unstarted entry. Start/removal ends it immediately.
        tokio::spawn(async move {
            tokio::select! {
                _ = done.changed() => {},
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    if let Some(registry) = registry.upgrade() {
                        match registry.lock() {
                            Ok(mut requests) => {
                                if requests.get(&id).is_some_and(|r| !r.started && r.deadline == deadline) {
                                    requests.remove(&id);
                                }
                            }
                            Err(error) => log::error!("Graph lease cleanup failed: {error}"),
                        };
                    }
                }
            }
        });
        Ok(())
    }

    fn cancel_owned(&self, id: &str, owner: &GraphReadOwner) -> Result<(), String> {
        let mut requests = self
            .0
            .lock()
            .map_err(|_| "Graph request registry poisoned")?;
        if let Some(request) = requests.get(id) {
            if &request.owner != owner {
                return Err("Graph request belongs to another caller".into());
            }
            request.context.cancel();
            if !request.started {
                requests.remove(id);
            }
        }
        Ok(())
    }

    fn release_owner(&self, owner: &GraphReadOwner) -> Result<(), String> {
        let mut requests = self
            .0
            .lock()
            .map_err(|_| "Graph request registry poisoned")?;
        requests.retain(|_, request| {
            if &request.owner == owner {
                request.context.cancel();
                // A started worker owns its entry and permit until it actually stops.
                request.started
            } else {
                true
            }
        });
        Ok(())
    }

    fn start_owned(
        &self,
        id: String,
        owner: &GraphReadOwner,
    ) -> Result<Arc<RegisteredGraphRead>, String> {
        let mut requests = self
            .0
            .lock()
            .map_err(|_| "Graph request registry poisoned")?;
        let request = requests
            .get(&id)
            .ok_or_else(|| format!("Unknown graph request id: {id}"))?;
        if &request.owner != owner {
            return Err("Graph request belongs to another caller".into());
        }
        if !request.started && request.deadline <= std::time::Instant::now() {
            requests.remove(&id);
            return Err(format!("Graph registration expired: {id}"));
        }
        let request = requests.get_mut(&id).expect("entry held under lock");
        if request.started {
            return Err(format!("Graph request already started: {id}"));
        }
        request.started = true;
        request.timer_done.send_replace(true);
        Ok(Arc::new(RegisteredGraphRead {
            registry: self.clone(),
            id,
            context: request.context.clone(),
        }))
    }

    #[cfg(test)]
    fn register(&self, id: String) -> Result<(), String> {
        self.register_owned(id, GraphReadOwner::Test, std::time::Duration::from_secs(30))
    }

    #[cfg(test)]
    fn cancel(&self, id: &str) -> Result<(), String> {
        self.cancel_owned(id, &GraphReadOwner::Test)
    }

    #[cfg(test)]
    fn start(&self, id: String) -> Result<Arc<RegisteredGraphRead>, String> {
        self.start_owned(id, &GraphReadOwner::Test)
    }
}

struct RegisteredGraphRead {
    registry: GraphRequests,
    id: String,
    context: hylla_storage::ReadContext,
}

impl Drop for RegisteredGraphRead {
    fn drop(&mut self) {
        // The last owner is the worker when a response disappears during a read.
        match self.registry.0.lock() {
            Ok(mut requests) => {
                requests.remove(&self.id);
            }
            Err(error) => log::error!("Graph request cleanup failed: {error}"),
        }
    }
}

pub(crate) async fn register_graph_read(
    state: &HyllaState,
    request_id: String,
    owner: GraphReadOwner,
) -> Result<(), String> {
    let lease = state
        .settings
        .graph_reads()
        .await
        .map_err(|e| e.to_string())?
        .lease()
        .map_err(|e| e.to_string())?;
    state
        .graph_requests
        .register_owned(request_id, owner, lease)
}

pub(crate) fn cancel_graph_read(
    state: &HyllaState,
    request_id: &str,
    owner: &GraphReadOwner,
) -> Result<(), String> {
    state.graph_requests.cancel_owned(request_id, owner)
}

pub(crate) fn release_graph_window(state: &HyllaState, label: &str) -> Result<(), String> {
    state
        .graph_requests
        .release_owner(&GraphReadOwner::Window(label.into()))
}

/// The webview must use the same declaration as native registration.
#[tauri::command]
pub async fn hylla_graph_reads_settings(
    state: State<'_, HyllaState>,
) -> Result<hylla_settings::GraphReads, String> {
    state
        .settings
        .graph_reads()
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn hylla_graph_view_register<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, HyllaState>,
    request_id: String,
) -> Result<(), String> {
    register_graph_read(
        &state,
        request_id,
        GraphReadOwner::Window(window.label().into()),
    )
    .await
}

#[tauri::command]
pub async fn hylla_graph_view_cancel<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, HyllaState>,
    request_id: String,
) -> Result<(), String> {
    cancel_graph_read(
        &state,
        &request_id,
        &GraphReadOwner::Window(window.label().into()),
    )
}

#[cfg(test)]
async fn registered_graph_view_impl(
    state: &HyllaState,
    query: GraphViewQuery,
    request_id: String,
) -> Result<GraphView, String> {
    owned_graph_view(state, query, request_id, &GraphReadOwner::Test).await
}

pub(crate) async fn owned_graph_view(
    state: &HyllaState,
    query: GraphViewQuery,
    request_id: String,
    owner: &GraphReadOwner,
) -> Result<GraphView, String> {
    let request = state.graph_requests.start_owned(request_id, owner)?;
    let context = request.context.clone();
    let _owner = CancelGraphReadOnDrop(context.clone());
    let mut cancelled = context.cancellation_signal().subscribe();
    let read = picker_read(state, PickerRead::Graph, move |api| async move {
        let _request = request;
        api.graph_view_with_context(query, context).await
    });
    tokio::select! {
        biased;
        _ = cancelled.wait_for(|value| *value) => Err("Graph view was cancelled".into()),
        result = read => result,
    }
}

pub(crate) async fn owned_graph_window(
    state: &HyllaState,
    query: hylla_fe_api::graph_window::Query,
    request_id: String,
    owner: &GraphReadOwner,
) -> Result<hylla_fe_api::graph_window::Reply, String> {
    let request = state.graph_requests.start_owned(request_id, owner)?;
    let context = request.context.clone();
    let _owner = CancelGraphReadOnDrop(context.clone());
    let mut cancelled = context.cancellation_signal().subscribe();
    let policy = state
        .settings
        .graph_reads()
        .await
        .map_err(|error| error.to_string())?;
    let read = picker_read(state, PickerRead::Graph, move |api| async move {
        let _request = request;
        api.graph_window_with_context(query, policy, context).await
    });
    tokio::select! {
        biased;
        _ = cancelled.wait_for(|value| *value) => Err("Graph window was cancelled".into()),
        result = read => result,
    }
}

#[tauri::command]
pub async fn hylla_graph_window<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, HyllaState>,
    query: hylla_fe_api::graph_window::Query,
    request_id: String,
) -> Result<hylla_fe_api::graph_window::Reply, String> {
    owned_graph_window(
        &state,
        query,
        request_id,
        &GraphReadOwner::Window(window.label().into()),
    )
    .await
}

struct CancelGraphReadOnDrop(hylla_storage::ReadContext);

impl Drop for CancelGraphReadOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

async fn graph_view_impl(state: &HyllaState, query: GraphViewQuery) -> Result<GraphView, String> {
    let context = hylla_storage::ReadContext::default();
    let _owner = CancelGraphReadOnDrop(context.clone());
    picker_read(state, PickerRead::Graph, move |api| async move {
        api.graph_view_with_context(query, context).await
    })
    .await
}

pub(crate) async fn owned_graph_view_compact(
    state: &HyllaState,
    query: GraphViewQuery,
    request_id: String,
    owner: &GraphReadOwner,
) -> Result<hylla_fe_api::compact_graph::CompactGraphView, String> {
    owned_graph_view(state, query, request_id, owner)
        .await
        .map(hylla_fe_api::compact_graph::CompactGraphView)
}

#[tauri::command]
pub async fn hylla_graph_view_compact<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, HyllaState>,
    query: GraphViewQuery,
    request_id: String,
) -> Result<hylla_fe_api::compact_graph::CompactGraphView, String> {
    owned_graph_view_compact(
        &state,
        query,
        request_id,
        &GraphReadOwner::Window(window.label().into()),
    )
    .await
}

/// A filtered, decl-level-by-default graph view for the FE's graph canvas.
#[tauri::command]
pub async fn hylla_graph_view<R: tauri::Runtime>(
    window: tauri::Window<R>,
    state: State<'_, HyllaState>,
    query: GraphViewQuery,
    request_id: String,
) -> Result<GraphView, String> {
    owned_graph_view(
        &state,
        query,
        request_id,
        &GraphReadOwner::Window(window.label().into()),
    )
    .await
}

#[cfg(feature = "wdio")]
#[derive(serde::Serialize)]
pub struct GraphDiagnostic {
    request_id: u32,
    native_return_us: u128,
    phases: Vec<hylla_fe_api::graph_diagnostics::Phase>,
    view: GraphView,
}

/// Count-only evidence; the graph payload still crosses the real IPC boundary.
#[cfg(feature = "wdio")]
#[tauri::command]
pub async fn hylla_graph_view_diagnostic(
    state: State<'_, HyllaState>,
    query: GraphViewQuery,
    request_id: u32,
) -> Result<GraphDiagnostic, String> {
    let started = std::time::Instant::now();
    let (result, phases) =
        hylla_fe_api::graph_diagnostics::collect(graph_view_impl(&state, query)).await;
    let view = result?;
    Ok(GraphDiagnostic {
        request_id,
        native_return_us: started.elapsed().as_micros(),
        phases,
        view,
    })
}

async fn search_impl(state: &HyllaState, query: SearchRequest) -> Result<Page<SearchHit>, String> {
    state.api.search(query).await.map_err(to_wire_err)
}

/// Runs a search-first query for the FE's search box, at the retrieval mode the
/// request DECLARES.
///
/// `SearchRequest`, not the storage query shape: a key this surface cannot
/// honour is refused naming it, and a declared vector mode reaches vector
/// retrieval instead of being dropped into a keyword answer.
#[tauri::command]
pub async fn hylla_search(
    state: State<'_, HyllaState>,
    query: SearchRequest,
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
    let context = hylla_storage::ReadContext::default();
    let _owner = CancelGraphReadOnDrop(context.clone());
    picker_read(state, PickerRead::Stats, move |api| async move {
        api.graph_stats_with_context(scope, context).await
    })
    .await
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
    let request = async { state.api.graph_head(scope).await.map_err(to_wire_err) };
    #[cfg(feature = "wdio")]
    let request = hylla_storage_sqlite::graph_diagnostics::native_head(request);
    request.await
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
) -> Result<IngestSummary, FeError> {
    state.api.ingest_start(request).await
}

/// Runs a code-only ingest SYNCHRONOUSLY, returning its terminal
/// [`IngestSummary`] — the call resolves only once the batch `apply` has landed
/// (U7 killed the fake-async run-handle/`ingest_status` polling seam), so a
/// failure can never present as a silently-stuck run. A refusal crosses as
/// [`FeError::wire_body`], the devserver's shape, so the form reads its data
/// rather than its prose.
#[tauri::command]
pub async fn hylla_ingest_start(
    state: State<'_, HyllaState>,
    request: IngestRequest,
) -> Result<IngestSummary, serde_json::Value> {
    ingest_start_impl(&state, request)
        .await
        .map_err(|err| err.wire_body())
}

async fn ingest_choices_impl(state: &HyllaState) -> Result<IngestChoices, String> {
    state.api.ingest_choices().await.map_err(to_wire_err)
}

/// Every artifact type and prompt set an ingest may declare, with the user's
/// saved prompt set per type — what the ingest form offers and pre-fills.
#[tauri::command]
pub async fn hylla_ingest_choices(state: State<'_, HyllaState>) -> Result<IngestChoices, String> {
    ingest_choices_impl(&state).await
}

/// Saves (or clears) the user's prompt set for one type. No ingest reads it;
/// the form shows it, pre-filled and visible.
#[tauri::command]
pub async fn hylla_ingest_type_default_set(
    state: State<'_, HyllaState>,
    request: IngestTypeDefaultRequest,
) -> Result<(), String> {
    state
        .api
        .ingest_type_default_set(request)
        .await
        .map_err(to_wire_err)
}

async fn enrichment_coverage_impl(
    state: &HyllaState,
    artifact: ArtifactRef,
) -> Result<EnrichmentCoverage, String> {
    picker_read(state, PickerRead::Coverage, move |api| async move {
        api.enrichment_coverage(artifact).await
    })
    .await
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

async fn card_answer_impl(
    runner: &CardAnswerRunner,
    registry: &WorkspaceRegistry,
    request: CardAnswerRequest,
) -> Result<CardAnswerOutcome, String> {
    // The files are paths the caller names, the phone included, so each must
    // be inside a folder open in Hylla before the answer is written.
    crate::attachments::files_authorized(registry, &request.sent_paths()).map_err(|r| r.error)?;
    runner.answer_request(request).await.map_err(|e| match e {
        // A refused file in the person's words: the answer was not written.
        hylla_fe_api::card_answer::CardAnswerError::Attachment(inner) => {
            hylla_fe_api::attachment_save::attachment_save_refusal(&inner).error
        }
        // A refused link in the person's words: the answer was not written.
        hylla_fe_api::card_answer::CardAnswerError::Link(inner) => {
            hylla_fe_api::card_write::card_write_refusal(&inner).error
        }
        // Who the person picked, refused in their words: nothing was written.
        hylla_fe_api::card_answer::CardAnswerError::Recipients(inner) => {
            hylla_fe_api::card_write::recipient_refusal(&inner).error
        }
        other => other.to_string(),
    })
}

/// The IPC leg of the devserver's `POST /card_answer`: the developer's answer to a card's
/// question, resolving once the run it resumed stops. A refusal is the typed error's text.
#[tauri::command]
pub async fn hylla_card_answer(
    state: State<'_, HyllaState>,
    registry: State<'_, WorkspaceRegistry>,
    request: CardAnswerRequest,
) -> Result<CardAnswerOutcome, String> {
    card_answer_impl(state.card_answer(), &registry, request).await
}

/// The IPC leg of the devserver's `POST /workflow_run`: the developer starts the declared workflow
/// the request names, resolving once that run stops or suspends. A refusal is the typed error's
/// text.
///
/// The request carries a live capability, so it is never logged and never echoed back.
#[tauri::command]
pub async fn hylla_workflow_run(
    state: State<'_, HyllaState>,
    request: WorkflowStartRequest,
) -> Result<WorkflowStartOutcome, String> {
    state
        .workflow_start()
        .start(request)
        .await
        .map_err(|e| e.to_string())
}

/// The BOOTSTRAP cascade: shipped definitions < the process environment.
///
/// `data_dir` is the chicken-and-egg key — settings.db cannot supply the path
/// to itself — so locating the root runs on this stack alone, before
/// [`build_cascade_with_settings`] can read a row.
fn build_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    push_shipped_defaults(&mut cascade);
    cascade.push(Layer::from_env());
    cascade
}

/// The shipped-definition layers, least specific in every cascade this shell
/// builds: the same list the command line and the devserver load.
fn push_shipped_defaults(cascade: &mut Cascade) {
    hylla_config::push_shipped_defaults(cascade)
        .expect("every shipped definition is a valid defaults layer (hylla-config)");
}

/// The GOVERNING startup cascade: shipped definitions < every declaring
/// `settings.db` row < the process environment — the stack every other host
/// resolves through.
///
/// PRECEDENCE is the correctness question. A settings row is a PERSISTED
/// declaration; the environment is PER-LAUNCH operator input and must outrank
/// it, or a bad stored width becomes unfixable by anyone who cannot reach the
/// db. Above the shipped definitions, the row beats what Hylla ships and loses
/// to what the operator says now.
///
/// A Finder-launched app inherits no `HYLLA_*` environment, so the rows are the
/// only route by which such a launch resolves `models.embed_content` at all —
/// without them the corpus opens vector-less and DL-161 makes ingest refuse.
///
/// A row that does not read back as its declaration refuses, naming the row:
/// skipping it would silently restore the shipped behaviour it replaces.
///
/// An absent settings.db contributes nothing and is not created: resolving
/// config must not mint state, and a file that does not exist provably holds no
/// declarations.
async fn build_cascade_with_settings(
    app_data_dir: Option<&Utf8Path>,
) -> Result<Cascade, Box<dyn std::error::Error>> {
    let bootstrap = build_cascade();
    let dirs = resolve_data_dirs(&bootstrap, app_data_dir)?;
    let path = &dirs.settings_db.path;

    let rows = if path.is_file() {
        // Bootstrap budget: settings rows cannot declare the budget that reads them.
        open_settings(&bootstrap, path)
            .await?
            .declared_layer()
            .await
            .map_err(|e| broken_row(&dirs.root.path, e))?
    } else {
        Layer::default()
    };

    let mut cascade = Cascade::new();
    push_shipped_defaults(&mut cascade);
    cascade.push(rows);
    cascade.push(Layer::from_env());
    Ok(cascade)
}

/// The cascade the launch reads before the state opens: what the file
/// explorer guards is declared there, and the explorer is installed first.
///
/// # Errors
/// As [`build_cascade_with_settings`], as a launch refusal.
pub fn launch_cascade() -> Result<Cascade, StartupError> {
    tauri::async_runtime::block_on(build_cascade_with_settings(None)).map_err(StartupError)
}

/// PERSISTENT-SEAM entry point (INV-010 / HYLLA.md §1 persistence split):
/// builds the real, on-disk-backed [`HyllaState`] from an optional fed
/// `app_data_dir` base.
///
/// A PURE function of `app_data_dir` + process env — takes no `tauri::App`, so
/// it is unit-testable without a live Tauri runtime. Path authority lives
/// ENTIRELY in `hylla-config`: [`resolve_data_dirs`] maps the fed base (or,
/// absent it — [`init_state`]'s `None` case — the platform default keyed on
/// `hylla_config::HYLLA_APP_ID`, never the Tauri bundle identifier) to the
/// corpus `hylla.db` + `settings.db` under one root, appending a `-dev` leaf
/// suffix in debug builds so repo-cloners never collide with an installed
/// release. This shell NEVER computes paths itself.
///
/// Creates the resolved root dir before opening either db (a fresh install may
/// not have it yet), so first run is a loud create, never a silent open-fail.
async fn build_state_with(
    app_data_dir: Option<Utf8PathBuf>,
) -> Result<HyllaState, Box<dyn std::error::Error>> {
    let cascade = build_cascade_with_settings(app_data_dir.as_deref()).await?;
    build_state_from(cascade, app_data_dir).await
}

/// The author of every answer, move and archive typed into this shell: the desktop is the
/// developer's own process.
pub(crate) const DEVELOPER: &str = hylla_fe_api::DEVELOPER;

/// THE ONE ROUTE to this host's api, every seam included.
///
/// Named rather than chained inside [`build_state_from`], which opens four
/// stores and resolves a data root: nothing spelled there is test-reachable, so
/// a seam chained there is one whose deletion leaves every suite green. The
/// devserver's `live_api` is the same shape for the same reason.
///
/// Rank tuning and the vector mode come from the SAME cascade an MCP server over
/// this corpus reads: an FE leg blending on compiled defaults while MCP blends
/// on the declaration makes one corpus answer two ways. Malformed = the typed
/// refusal, never a silent default.
///
/// A content-embedding route that does not resolve is CARRIED, never fatal:
/// `init_state` refuses the launch on that result, so aborting here would take
/// the unrelated terminal, editor and git surfaces down and print the cause
/// only to stderr. The typed error surfaces at the ingest that needs it.
fn desktop_api(
    cascade: &Cascade,
    storage: Arc<dyn Storage>,
    settings: &SettingsDb,
    lsp_workspace_root: Utf8PathBuf,
    embedding_dim: Option<&hylla_config::Resolved<std::num::NonZeroU32>>,
) -> Result<LiveFeApi, Box<dyn std::error::Error>> {
    let w = hylla_config::resolve_weights_config(cascade)?;
    let vector = hylla_config::resolve_vector_search(cascade)?;
    let api = LiveFeApi::new(storage)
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
        // Read per ingest from the same settings.db, so a server the user
        // declares while the app runs is honoured without a relaunch.
        .with_language_server_source(Arc::new(settings.clone()))
        // Where GDD later finds the checkout these path ids are relative to;
        // without it every disk leg on a freshly ingested artifact refuses.
        .with_artifact_root_sink(Arc::new(settings.clone()))
        // The SAME gate the MCP and CLI ingest hosts run: a profile that can no
        // longer serve this artifact refuses before a node is published.
        .with_prompt_profile_gate(Arc::new(hylla_fe_api::SettingsPromptGate::new(
            settings.clone(),
        )))
        // Servers are rooted at a copy under this host's resolved data dir,
        // never at the repository: a server writes into the tree it is rooted
        // at, and ingest must leave the checkout exactly as it found it.
        .with_lsp_workspace_root(lsp_workspace_root);
    Ok(match embedding_dim {
        Some(dim) => {
            let resolved = resolve_content_embedding_runtime(cascade, dim);
            if let Err(err) = &resolved {
                log::error!(
                    "hylla: models.{EMBED_CONTENT_ALGO} is declared but its route did not resolve: {err}; ingest will refuse with this cause"
                );
            }
            api.with_content_embedding(resolved)
        }
        None => api,
    })
}

/// This app binary, as the gate every agent it spawns launches: `main` answers the gate argv
/// before the window starts.
fn own_gate() -> Result<hylla_fe_api::GateProgram, Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let exe = Utf8PathBuf::from_path_buf(exe)
        .map_err(|p| format!("app binary path is not UTF-8: {}", p.display()))?;
    Ok(hylla_fe_api::GateProgram::new(exe)?)
}

/// [`build_state_with`] with the governing [`Cascade`] INJECTED — the seam that
/// makes path + width resolution testable against an explicit layer stack
/// without ever mutating the process environment.
///
/// DIMENSION-FIRST (DL-88/89): the corpus vector width resolves from the SAME
/// cascade BEFORE this call creates the root directory or opens either db, and
/// is configured BEFORE `ensure_schema` renders the vector column's DDL — so a
/// missing/invalid width fails loud before THIS CALL creates or opens any
/// corpus path (pre-existing state from an earlier run is untouched), and the
/// index is built at the operator's width rather than a hardcoded constant.
/// `None` = honestly vector-less (a legitimate state, REPORTED not silent).
///
/// Takes the cascade by value because the runner it hosts resolves run bounds from it at each
/// answer.
async fn build_state_from(
    owned: Cascade,
    app_data_dir: Option<Utf8PathBuf>,
) -> Result<HyllaState, Box<dyn std::error::Error>> {
    let cascade = &owned;
    let dirs = resolve_data_dirs(cascade, app_data_dir.as_deref())?;
    // Width BEFORE any path creation/open: the shared config-authority resolver
    // owns the probe inventory + typed fail-loud rules (incl. the Em5K
    // empty-table limitation documented at `resolve_optional_embedding_dim`).
    let embedding_dim = models::resolve_optional_embedding_dim(cascade, EMBED_CONTENT_ALGO)?;
    if embedding_dim.is_none() {
        // `log` (not `tracing`) — the app shell's logging facade.
        log::info!(
            "hylla: no models.{EMBED_CONTENT_ALGO} model/dimension key resolved from the app cascade (probed models.{EMBED_CONTENT_ALGO} plus {}); no shipped default, settings.db model row or HYLLA_ environment declaration supplied one; vector capability will not be configured",
            models::MODEL_ENTRY_LEAF_FIELDS.join(", ")
        );
    }

    // Before any path exists, like the width: an incoherent declaration leaves
    // no state behind.
    let write_contention = resolve_write_contention(cascade)?;

    // Root may not exist yet; both dbs land under it. create_dir_all idempotent.
    std::fs::create_dir_all(dirs.root.path.as_std_path())?;

    let storage: Arc<dyn Storage> = Arc::new(
        open_corpus(&dirs, embedding_dim.as_ref(), write_contention)
            .await
            .map_err(|e| StoreOpenError::at(&dirs.corpus_db.path, e))?,
    );

    // Open + migrate `settings.db` at the same persistent root; held for life.
    let settings = open_settings(cascade, &dirs.settings_db.path).await?;
    let (harness_ts_donor, kept_edits) = seed_and_capture_donor(&settings).await?;
    // This build's own root decides which phone app a question push opens:
    // Hylla's root seeds the stable scheme, Hylla Dev's `-dev` root the dev one.
    settings.seed_question_link(dirs.flavor()).await?;
    let work_path = dirs.work_db().path;
    // Every item the person or the app writes stores its writer's id.
    let work = WorkGraph::open(&dirs, cascade)
        .await
        .map_err(|e| StoreOpenError::at(&work_path, e))?
        .with_author_ids(settings.clone());
    // A marked copy whose send never landed and has waited past its keep goes
    // at launch. The app opens whatever this finds; the next send sweeps again.
    if let Err(e) = hylla_fe_api::unsent_upload::sweep(&work, &settings).await {
        log::warn!("hylla: files saved for sends that never landed were not swept: {e}");
    }

    // Same cascade, same width the index was rendered at, and the SHARED
    // resolver reached through the fe-api seam — this shell never gains a
    // second definition of the embedding declaration.
    let api: Arc<dyn FeApi> = Arc::new(desktop_api(
        cascade,
        storage,
        &settings,
        dirs.lsp_workspaces().path,
        embedding_dim.as_ref(),
    )?);
    let audit_path = dirs.audit_db().path;
    let audit = AuditDb::open(&audit_path, hylla_settings::declared_lock_policy(cascade)?)
        .await
        .map_err(|e| StoreOpenError::at(&audit_path, e))?;
    let gate = own_gate()?;
    crate::attachments::clear_copies(dirs.attachment_copies().path.as_std_path());
    let board_sessions = dirs.board_sessions().path.into_std_path_buf();
    let workflow_start = WorkflowStarter::new(
        settings.clone(),
        audit.clone(),
        dirs.clone(),
        owned.clone(),
        Author::new(DEVELOPER)?,
        gate.clone(),
    );
    let card_answer = CardAnswerRunner::open(
        settings.clone(),
        audit,
        dirs,
        owned.clone(),
        Author::new(DEVELOPER)?,
        gate,
    )
    .await
    .map_err(|e| StoreOpenError::at(&work_path, e))?;
    Ok(HyllaState {
        api,
        picker_reads: Arc::new(tokio::sync::Semaphore::new(1)),
        graph_requests: GraphRequests::default(),
        #[cfg(test)]
        picker_workers_created: std::sync::atomic::AtomicUsize::new(0),
        settings,
        harness_ts_donor,
        kept_edits,
        work,
        cascade: owned,
        card_answer,
        workflow_start,
        part_reads: crate::attachments::PartReads::default(),
        uploads: hylla_fe_api::attachment_save::Uploads::default(),
        board_sessions,
    })
}

/// The corpus write-contention policy `cascade` declares, as the adapter's
/// value type.
fn resolve_write_contention(
    cascade: &Cascade,
) -> Result<hylla_storage_sqlite::WriteContention, Box<dyn std::error::Error>> {
    Ok(hylla_storage_sqlite::WriteContention::from(
        hylla_settings::declared_lock_policy(cascade)?,
    ))
}

/// Opens `settings.db` under the `storage.write.*` budget `cascade` declares:
/// the CLI, `hylla serve` and a devserver may hold the file mid-write, and a
/// launch meeting that is contention to wait out, not a fault. An exhausted
/// budget is `SettingsError::OpenLockContended`, refused by the launch path.
async fn open_settings(
    cascade: &Cascade,
    path: &Utf8Path,
) -> Result<SettingsDb, Box<dyn std::error::Error>> {
    let declared = hylla_config::resolve_storage_write_contention(cascade)?;
    let budget = hylla_settings::OpenLockBudget::from_declared(&declared)?;
    Ok(SettingsDb::open_with_lock_budget(path, budget)
        .await
        .map_err(|e| StoreOpenError::at(path, e))?)
}

/// Opens the corpus under an existing root with the already-resolved
/// declarations applied before any schema write.
async fn open_corpus(
    dirs: &hylla_config::DataDirs,
    embedding_dim: Option<&hylla_config::Resolved<std::num::NonZeroU32>>,
    write_contention: hylla_storage_sqlite::WriteContention,
) -> Result<SqliteStorage, Box<dyn std::error::Error>> {
    let storage = SqliteStorage::open_local(&dirs.corpus_db.path).await?;
    // The CLI and devserver may hold the same file; `ensure_schema` below is
    // already a write that can meet their lock.
    storage.configure_write_contention(write_contention).await?;
    // Width BEFORE schema: `ensure_vector_schema` (run by `ensure_schema`)
    // renders the vector column from the configured width, so configuring after
    // it would leave the store in the typed configure-after-ensure state.
    if let Some(dim) = embedding_dim {
        storage.configure_embedding_dim(dim.value)?;
    }
    // Fully-qualified so this resolves to `Storage::ensure_schema` (aggregate
    // base + FTS5 + vector DDL), not `SqliteStorage`'s inherent `ensure_schema`.
    Storage::ensure_schema(&storage).await?;
    Ok(storage)
}

/// Idempotently seeds the default harness profiles (INV-204 — so the FE
/// harness list is never empty on first run) and the shipped workflow
/// definitions and prompts, and returns one row as the
/// [`HyllaState::harness_ts_donor`]. Seeding always leaves ≥3 rows, so the
/// capture never fails on a real db; an empty result is a loud error, never a
/// silent skip.
async fn seed_and_capture_donor(
    settings: &SettingsDb,
) -> Result<(HarnessProfile, Vec<String>), Box<dyn std::error::Error>> {
    // Conffile rule: an unedited shipped row moves to a newer shipped
    // declaration, an edited one is kept and named, so the operator learns a
    // fix exists that their edit is holding back.
    let workflow = hylla_workflow::seed_shipped_defaults(settings).await?;
    let routes = settings.seed_default_agent_routes().await?;
    let ingest = settings.seed_default_ingest_declarations().await?;
    let kept_edits = workflow
        .composites_newer_shipped
        .iter()
        .map(|name| hylla_settings::shipped_row_id(hylla_settings::COMPOSITE_SEED_SET, name))
        .chain(routes.edited_kept)
        .chain(ingest.edited_kept)
        .collect();
    settings.seed_default_phone_link().await?;
    // A phone given the whole app must gain a command this release adds, or
    // the screen that needs it is refused on the phone alone.
    match settings.phone_link_follow_full_app().await? {
        hylla_settings::FullAppFollow::Updated { added } => log::info!(
            "hylla: the phone's whole-app list gained what this release ships: {}",
            added.join(", ")
        ),
        hylla_settings::FullAppFollow::EditedKept { missing } if !missing.is_empty() => {
            log::warn!(
                "hylla: your list of what the phone may start is kept; it leaves out {} shipped \
                 command(s): {}. Allow them in Settings > Pairing.",
                missing.len(),
                missing.join(", ")
            );
        }
        _ => {}
    }
    settings.seed_default_address_order().await?;
    settings.seed_default_phone_link_routes().await?;
    settings.seed_default_network_check().await?;
    // Insert-if-absent: an attachment read refuses without a declared limit.
    settings.seed_default_attachment_limits().await?;
    // Insert-if-absent: a marked copy is saved only where its keep is declared.
    settings.seed_default_unsent_upload_keep().await?;
    // Insert-if-absent: a new attachment refuses without a declared folder.
    settings.seed_default_attachment_folder().await?;
    // Insert-if-absent: older board names that still reach their session.
    settings.seed_default_board_aliases().await?;
    // Insert-if-absent: what the person writes starts addressed to these.
    settings.seed_default_board_recipients().await?;
    // Insert-if-absent: how long a session stays in the recipient picker.
    settings.seed_default_board_sessions().await?;
    settings.seed_default_graph_reads().await?;
    settings.seed_default_notices().await?;
    settings.seed_default_terminal_sessions().await?;
    // Insert-if-absent: board embeddings ship off; a person's choice survives.
    settings.seed_default_board_search().await?;
    // Insert-if-absent: a board view refuses to keep up without it.
    settings.seed_default_board_sync().await?;
    let donor = settings
        .harness_list(Some(1))
        .await?
        .items
        .into_iter()
        .next()
        .ok_or("seed_default_harness_profiles produced no rows")?;
    Ok((donor, kept_edits))
}

/// Blocks the setup thread to build the real, on-disk [`HyllaState`] at the
/// PLATFORM-DEFAULT root (`hylla_config::HYLLA_APP_ID`) — called from the
/// `run()` setup, `.manage()`d alongside the shell's own states.
///
/// Feeds `None` (not a Tauri `app_data_dir`) because it is `.manage()`d without
/// an `App` handle in scope; the platform default is keyed on
/// `hylla_config::HYLLA_APP_ID`, never the Tauri bundle identifier, so the
/// desktop lands on the one root every other host resolves.
///
/// The shell has no degraded mode without its graph backend, so a failure is a
/// launch refusal — never a panic, which under `panic = "abort"` and a
/// windowless subsystem leaves the operator a crash report and no text.
///
/// Takes the data directory's [`Claim`](crate::instance::Claim), so no build
/// of the app can open these databases before it knows no other app has them.
pub fn init_state(_claim: &crate::instance::Claim) -> Result<HyllaState, StartupError> {
    tauri::async_runtime::block_on(build_state_with(None)).map_err(StartupError)
}

/// The shipped unit declaration with every language declared serverless and no
/// server row: an embedding ingest classifies real parser output as production
/// does, without depending on a language server installed on the test host.
#[cfg(test)]
async fn serverless_unit_declarations() -> SettingsDb {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    settings
        .seed_default_unit_rules()
        .await
        .expect("shipped unit-rule seed");
    let languages = settings
        .unit_language_requirements()
        .await
        .expect("seeded server requirements");
    for language in languages.keys() {
        settings
            .unit_language_set_requires_server(language, false)
            .await
            .expect("declare the language serverless");
    }
    settings
}

/// The cascade [`test_state`]'s runner opens its stores under, so a test can
/// seed the runner's own `work.db`.
#[cfg(test)]
pub(crate) fn test_cascade(root: &std::path::Path) -> Cascade {
    // Hylla's data folder sits below `root`, so a test's own files beside it
    // are files on the computer, which Hylla may attach, as in the app.
    let data = root.join("data");
    let root_text = data.to_str().expect("utf-8 root");
    let mut cascade = Cascade::new();
    push_shipped_defaults(&mut cascade);
    cascade.push(Layer::defaults(&format!("data_dir = {root_text:?}\n")).expect("valid toml"));
    cascade
}

/// The `work.db` [`test_state`]'s runner answers from and its board reads.
#[cfg(test)]
pub(crate) async fn test_runner_work(root: &std::path::Path) -> WorkGraph {
    let cascade = test_cascade(root);
    let dirs = resolve_data_dirs(&cascade, None).expect("resolve");
    WorkGraph::open(&dirs, &cascade).await.expect("work.db")
}

/// A board card in a declared column with one open question. Returns the card
/// and question ids.
#[cfg(test)]
pub(crate) async fn seed_board_question(work: &WorkGraph, key: &str) -> (String, String) {
    use hylla_fe_api::{DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkNodeKind};

    let author = || Author::new("orchestrator").expect("author");
    let card = work
        .create_card(
            NewCard {
                key: key.to_owned(),
                author: author(),
                title: "pick a name".to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["todo"]).expect("columns"),
        )
        .await
        .expect("board card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: format!("q-{key}"),
                author: author(),
                body: "which name?".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("a question on it");
    (card.id.as_str().to_owned(), question.id.as_str().to_owned())
}

/// A board card asking the person to approve setting `key` to `value`, made
/// as the MCP gate makes it: the write runs on a copy of `settings`, and what
/// it changed is the request. Returns the card and question ids.
#[cfg(test)]
pub(crate) async fn seed_settings_request(
    work: &WorkGraph,
    settings: &hylla_settings::SettingsDb,
    key: &str,
    value: serde_json::Value,
) -> (String, String) {
    use hylla_fe_api::NewCard;

    let author = || Author::new("orch").expect("author");
    let copy = settings.scratch_copy().await.expect("copy settings.db");
    copy.db()
        .setting_set(key, &value)
        .await
        .expect("write the copy");
    let changes = copy.changes().await.expect("what the write changed");
    // Where the MCP gate puts it: the first column that asks the person.
    let columns = hylla_work::board_columns(settings)
        .await
        .expect("the board's columns");
    let waiting = columns
        .list()
        .iter()
        .find(|c| c.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    let card = work
        .create_card(
            NewCard {
                key: format!("ask-{key}"),
                author: author(),
                title: "Settings change".to_owned(),
                column: waiting,
                body: String::new(),
                to: Vec::new(),
            },
            &columns.declared().expect("declared columns"),
        )
        .await
        .expect("board card");
    let limits = hylla_work::WorkLimits::resolve(&test_cascade_for_limits()).expect("limits");
    let question = work
        .ask_settings(
            &card.id,
            hylla_work::NewQuestion {
                key: format!("q-ask-{key}"),
                author: author(),
                title: "Approve this settings change?".to_owned(),
                body: format!("1 setting would change: {key}"),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            hylla_work::AskedChange {
                reason: None,
                calls: vec![hylla_work::SettingsCall {
                    tool: "hylla_settings_probe_set".to_owned(),
                    arguments: value,
                }],
                changes,
            },
            &limits,
        )
        .await
        .expect("the request on it");
    (card.id.as_str().to_owned(), question.id.as_str().to_owned())
}

/// The shipped board limits, for a seeded question.
#[cfg(test)]
fn test_cascade_for_limits() -> hylla_config::Cascade {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
            .expect("limits definition"),
    );
    cascade
}

/// The vector width the test corpus and its loopback model share.
#[cfg(test)]
const TEST_EMBEDDING_DIM: u32 = 8;

/// Every component of the vector the loopback model answers.
#[cfg(test)]
const LOOPBACK_COMPONENT: f32 = 0.5;

/// The vector the loopback model answers every input with, for probes that
/// read persisted rows back.
#[cfg(test)]
fn loopback_vector() -> Vec<f32> {
    vec![LOOPBACK_COMPONENT; TEST_EMBEDDING_DIM as usize]
}

/// Hylla's own embedding client, aimed at a loopback OpenAI-compatible model:
/// the model is the boundary, so the client an ingest runs is the one the app
/// holds.
#[cfg(test)]
fn loopback_embedding_runtime() -> hylla_fe_api::ContentEmbeddingRuntime {
    const MODEL: &str = "hylla-app-test-embedding-model";
    let width = std::num::NonZeroU32::new(TEST_EMBEDDING_DIM).expect("nonzero width");
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        TEST_EMBEDDING_DIM as usize,
    );
    let embedder = hylla_llm::OpenAiCompat::bounded(
        format!("{base}/v1"),
        MODEL,
        None,
        std::time::Duration::from_secs(5),
        std::time::Duration::from_secs(5),
        hylla_llm::DeclaredWidth {
            width,
            request: false,
        },
    )
    .expect("a loopback client builds");
    hylla_fe_api::ContentEmbeddingRuntime::new(
        embedder,
        hylla_llm::GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            // Wide enough that a fixture's inputs ride one request: these
            // fixtures assert wiring, never the partition.
            batch: hylla_llm::BatchLimits {
                max_batch_tokens: std::num::NonZeroUsize::new(usize::MAX).expect("non-zero"),
                max_batch_items: None,
                max_batch_bytes: None,
            },
        },
        hylla_llm::TokenCounter::resolve(hylla_llm::CL100K_BASE).expect("wired tokenizer"),
        MODEL,
        width,
        hylla_llm::FallbackPolicy::Reject,
    )
    .expect("loopback runtime values are self-consistent")
}

/// A real state whose corpus embeds through Hylla's own client against a
/// loopback model, so an ingest of eligible content lands vectors rather than
/// the DL-161 refusal. `root` holds the runner's stores and must outlive the
/// state.
#[cfg(test)]
pub(crate) async fn test_state(root: &std::path::Path) -> (HyllaState, Arc<SqliteStorage>) {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    // Width BEFORE schema — `ensure_schema` renders the vector column, and the
    // runtime/storage width must match or an embed never reaches a row.
    storage
        .configure_embedding_dim(
            std::num::NonZeroU32::new(TEST_EMBEDDING_DIM).expect("nonzero width"),
        )
        .expect("configure embedding dimension");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    let storage = Arc::new(storage);
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    let (harness_ts_donor, kept_edits) = seed_and_capture_donor(&settings).await.expect("donor");
    let api: Arc<dyn FeApi> = Arc::new(
        LiveFeApi::new(storage.clone())
            .with_content_embedding(Ok(loopback_embedding_runtime()))
            .with_language_server_source(Arc::new(serverless_unit_declarations().await))
            .with_prompt_profile_gate(Arc::new(hylla_fe_api::SettingsPromptGate::new(
                settings.clone(),
            ))),
    );
    let cascade = test_cascade(root);
    let dirs = resolve_data_dirs(&cascade, None).expect("resolve");
    assert!(dirs.root.path.as_std_path().starts_with(root));
    std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("root");
    // The board reads the same work.db the answer runner writes, as in the
    // app, so what an answer attaches is what a reader can reach; its writers
    // are known by id, as in the app.
    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .expect("work.db")
        .with_author_ids(settings.clone());
    let board_sessions = dirs.board_sessions().path.into_std_path_buf();
    let audit = AuditDb::open_in_memory().await.expect("audit");
    let gate = own_gate().expect("the test binary is the gate");
    let workflow_start = WorkflowStarter::new(
        settings.clone(),
        audit.clone(),
        dirs.clone(),
        cascade.clone(),
        Author::new(DEVELOPER).expect("author"),
        gate.clone(),
    );
    let card_answer = CardAnswerRunner::open(
        settings.clone(),
        audit,
        dirs,
        cascade.clone(),
        Author::new(DEVELOPER).expect("author"),
        gate,
    )
    .await
    .expect("runner");
    (
        HyllaState {
            api,
            picker_reads: Arc::new(tokio::sync::Semaphore::new(1)),
            graph_requests: GraphRequests::default(),
            picker_workers_created: std::sync::atomic::AtomicUsize::new(0),
            settings,
            harness_ts_donor,
            kept_edits,
            work,
            cascade,
            card_answer,
            workflow_start,
            part_reads: crate::attachments::PartReads::default(),
            uploads: hylla_fe_api::attachment_save::Uploads::default(),
            board_sessions,
        },
        storage,
    )
}

/// [`test_state`] with `declared` (TOML) laid over its cascade, as models a
/// user declared before launch are: the app resolves models from the cascade
/// it opened with.
#[cfg(test)]
pub(crate) async fn test_state_declaring(
    root: &std::path::Path,
    declared: &str,
) -> (HyllaState, Arc<SqliteStorage>) {
    let (mut state, storage) = test_state(root).await;
    state
        .cascade
        .push(Layer::defaults(declared).expect("valid toml"));
    (state, storage)
}

#[cfg(test)]
mod tests {
    use hylla_config::PathProvenance;
    use hylla_model::{ArtifactRef, Snapshot};
    use hylla_storage::ArtifactMeta;
    // Test-only: the width-proof asserts the EXACT adapter error under
    // `StorageError::Backend`; production code here never names it.
    use hylla_storage_sqlite::SqliteError;

    use super::*;

    /// THIS HOST'S WIRING, not the seams' behaviour. Each seam is proven in
    /// `hylla_fe_api::api`; what no test could see is whether the desktop shell
    /// hands them to the api at all. ALL THREE, and driven through
    /// [`desktop_api`] — the shell's ONLY route to an api — because a lock on a
    /// helper `build_state_from` could reach around survived the deletion of the
    /// whole call.
    ///
    /// What each absence costs: no gate publishes graphs a later enrichment
    /// refuses node by node; no language-server source leaves every language
    /// undeclared, so no cross-file edge comes from a server; no artifact-root
    /// sink leaves every GDD disk leg on a freshly ingested artifact refusing.
    ///
    /// The control is an api built WITHOUT the wiring, which must carry none of
    /// the three — without it accessors answering `Some` unconditionally would
    /// pass.
    #[tokio::test]
    async fn the_desktop_shell_wires_every_ingest_seam_onto_its_api() {
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        let storage: Arc<dyn Storage> =
            Arc::new(SqliteStorage::open_in_memory().await.expect("corpus"));

        let bare = LiveFeApi::new(Arc::clone(&storage));
        assert!(
            bare.prompt_profile_gate().is_none()
                && bare.language_server_source().is_none()
                && bare.artifact_root_sink().is_none(),
            "an unwired api already carries a seam, so the assertions below prove nothing"
        );

        let wired = desktop_api(
            &explicit_cascade(""),
            storage,
            &settings,
            Utf8PathBuf::from("/tmp/hylla-desktop-seams"),
            None,
        )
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
    }

    /// Carries the SHARED in-process runtime, so an ingest of eligible content
    /// embeds here exactly as a declared host does: without it every such test
    /// would only ever observe the DL-161 refusal.
    /// The returned dir holds the runner's stores; it lives as long as the state does.
    async fn state() -> (HyllaState, Arc<SqliteStorage>, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let (state, storage) = test_state(dir.path()).await;
        (state, storage, dir)
    }

    #[cfg(all(feature = "wdio", target_os = "macos"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires reviewed clone identity receipt; startup writes only to the owned clone"]
    async fn native_clone_picker_diagnostic() {
        use hylla_fe_api::graph_diagnostics::{collect_route, record, record_elapsed};
        use sha2::{Digest, Sha256};
        use std::{io::Read, os::unix::fs::MetadataExt, path::Path};

        const ROOT: &str = "/Volumes/HyllaBuild/hylla-lanetest-dogfoodview/data";
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Identity {
            path: String,
            dev: u64,
            ino: u64,
            nlink: u64,
            size: u64,
            sha256: String,
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Receipt {
            root: String,
            reviewed: bool,
            files: Vec<Identity>,
            absent: Vec<String>,
        }
        let receipt: Receipt = serde_json::from_str(
            &std::env::var("HYLLA_NATIVE_DIAGNOSTIC_IDENTITY_RECEIPT")
                .expect("caller-provided reviewed identity receipt JSON required"),
        )
        .expect("identity receipt JSON");
        assert!(receipt.reviewed, "receipt must be reviewed before this run");
        assert_eq!(receipt.root, ROOT, "only the exact owned clone is allowed");
        let root = Path::new(ROOT);
        assert_eq!(std::fs::canonicalize(root).expect("clone root"), root);
        assert!(std::fs::symlink_metadata(root)
            .expect("root metadata")
            .is_dir());
        let mut expected = std::collections::BTreeSet::new();
        for name in ["hylla.db", "settings.db", "work.db", "audit.db"] {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let path = root.join(format!("{name}{suffix}"));
                let text = path.to_str().expect("UTF-8 path").to_owned();
                assert!(expected.insert(text.clone()));
                let identities: Vec<_> = receipt
                    .files
                    .iter()
                    .filter(|file| file.path == text)
                    .collect();
                let absent = receipt.absent.iter().filter(|file| **file == text).count();
                assert_eq!(
                    identities.len() + absent,
                    1,
                    "each DB and sidecar needs one receipt entry"
                );
                if absent == 1 {
                    assert!(!suffix.is_empty(), "all four databases must already exist");
                    assert_eq!(
                        std::fs::symlink_metadata(&path).unwrap_err().kind(),
                        std::io::ErrorKind::NotFound
                    );
                    continue;
                }
                let identity = identities[0];
                let before = std::fs::symlink_metadata(&path).expect("file metadata");
                assert!(
                    before.is_file(),
                    "database or sidecar must be a regular file"
                );
                assert_eq!(std::fs::canonicalize(&path).expect("canonical file"), path);
                assert_eq!(
                    (before.dev(), before.ino(), before.nlink(), before.len()),
                    (identity.dev, identity.ino, identity.nlink, identity.size),
                    "reviewed identity changed"
                );
                assert_eq!(before.nlink(), 1, "refuse hard-linked database state");
                let mut file = std::fs::File::open(&path).expect("identity hash input");
                let opened = file.metadata().expect("opened metadata");
                assert_eq!((opened.dev(), opened.ino()), (before.dev(), before.ino()));
                let mut hash = Sha256::new();
                let mut buffer = [0u8; 65536];
                loop {
                    let count = file.read(&mut buffer).expect("identity bytes");
                    if count == 0 {
                        break;
                    }
                    hash.update(&buffer[..count]);
                }
                let digest = hash
                    .finalize()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>();
                assert_eq!(digest, identity.sha256, "reviewed hash changed");
                let after = std::fs::symlink_metadata(&path).expect("identity after hashing");
                assert_eq!(
                    (
                        after.dev(),
                        after.ino(),
                        after.len(),
                        after.mtime(),
                        after.mtime_nsec()
                    ),
                    (
                        before.dev(),
                        before.ino(),
                        before.len(),
                        before.mtime(),
                        before.mtime_nsec()
                    ),
                    "state changed during preflight"
                );
            }
        }
        assert_eq!(
            receipt.files.len() + receipt.absent.len(),
            expected.len(),
            "unexpected receipt entries"
        );
        let query: GraphViewQuery = serde_json::from_str(
            &std::env::var("HYLLA_GRAPH_DIAGNOSTIC_QUERY").expect("explicit query JSON required"),
        )
        .expect("graph query");
        let Scope::Artifact(artifact) = &query.scope else {
            panic!("artifact scope required")
        };
        let artifact = artifact.clone();
        let mut cascade = Cascade::new();
        for definition in hylla_config::SHIPPED_DEFAULTS_TOML {
            cascade.push(Layer::defaults(definition).expect("shipped definition"));
        }
        // No environment or user-config layer can redirect the four stores.
        cascade.push(
            Layer::defaults(&format!("data_dir = {ROOT:?}\n")).expect("clone root declaration"),
        );
        let dirs = resolve_data_dirs(&cascade, None).expect("clone paths");
        assert_eq!(dirs.root.path.as_str(), ROOT);
        assert_eq!(
            dirs.corpus_db.path,
            Utf8PathBuf::from(ROOT).join("hylla.db")
        );
        let (state, _) = collect_route("startup", async {
            record_elapsed("startup_begin", 0, 0, 0, 0);
            let started = std::time::Instant::now();
            let rows = open_settings(&cascade, &dirs.settings_db.path)
                .await
                .expect("reviewed clone settings")
                .declared_layer()
                .await
                .expect("clone declarations");
            cascade.push(rows);
            let declared_dirs = resolve_data_dirs(&cascade, None).expect("declared clone paths");
            assert_eq!(
                declared_dirs.root.path, dirs.root.path,
                "settings redirect root"
            );
            assert_eq!(
                declared_dirs.corpus_db.path, dirs.corpus_db.path,
                "settings redirect corpus"
            );
            assert_eq!(
                declared_dirs.settings_db.path, dirs.settings_db.path,
                "settings redirect settings"
            );
            assert_eq!(
                declared_dirs.work_db(),
                dirs.work_db(),
                "settings redirect work"
            );
            assert_eq!(
                declared_dirs.audit_db(),
                dirs.audit_db(),
                "settings redirect audit"
            );
            let state = build_state_from(cascade, None)
                .await
                .expect("actual desktop startup");
            record("startup_return", started, 0, 0, 0);
            state
        })
        .await;
        for route in [
            PickerRead::Coverage,
            PickerRead::Stats,
            PickerRead::Graph,
            PickerRead::Graph,
            PickerRead::Stats,
            PickerRead::Coverage,
        ] {
            let (_, phases) = collect_route(route.diagnostic_label(), async {
                record_elapsed("native_call_begin", 0, 0, 0, 0);
                let started = std::time::Instant::now();
                let (nodes, edges) = match route {
                    PickerRead::Coverage => {
                        let value = enrichment_coverage_impl(&state, artifact.clone())
                            .await
                            .expect("coverage");
                        (value.total_nodes as usize, 0)
                    }
                    PickerRead::Stats => {
                        let value = graph_stats_impl(&state, Some(query.scope.clone()))
                            .await
                            .expect("stats");
                        (value.node_count as usize, value.edge_count as usize)
                    }
                    PickerRead::Graph => {
                        let value = graph_view_impl(&state, query.clone()).await.expect("view");
                        let counts = (value.nodes.len(), value.edges.len());
                        drop(value);
                        counts
                    }
                };
                record("native_call_return", started, nodes, edges, 0);
            })
            .await;
            assert!(!phases.is_empty());
            assert!(phases
                .iter()
                .all(|phase| phase.collection_id == phases[0].collection_id
                    && phase.route == route.diagnostic_label()));
        }
    }

    async fn picker_read_control(state: &HyllaState, route: PickerRead) -> Result<(), String> {
        use hylla_test_support::fixtures::make_many_nodes;

        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        match route {
            PickerRead::Graph => {
                let view = graph_view_impl(
                    state,
                    GraphViewQuery {
                        scope: Scope::Artifact(artifact.clone()),
                        kinds: Vec::new(),
                        include_concept_groups: false,
                    },
                )
                .await?;
                let expected: std::collections::BTreeSet<_> = make_many_nodes(&artifact, 257, 1)
                    .into_iter()
                    .map(|node| node.core.id)
                    .collect();
                let actual: std::collections::BTreeSet<_> =
                    view.nodes.iter().map(|node| node.id.clone()).collect();
                if actual != expected
                    || view.nodes.len() != 257
                    || view.node_total != 257
                    || view.edge_total != 0
                    || !view.edges.is_empty()
                    || view.truncated
                {
                    return Err("native graph lost fixture identities or totals".into());
                }
            }
            PickerRead::Stats => {
                let stats = graph_stats_impl(state, Some(Scope::Artifact(artifact))).await?;
                if stats.node_count != 257 || stats.edge_count != 0 {
                    return Err("native stats lost fixture totals".into());
                }
            }
            PickerRead::Coverage => {
                let coverage = enrichment_coverage_impl(state, artifact).await?;
                if coverage.total_nodes != 257
                    || coverage.summarized_nodes != 0
                    || coverage.coverage_ratio != 0.0
                {
                    return Err("native coverage lost fixture totals".into());
                }
            }
        }
        Ok(())
    }

    // Serial admission is the chosen contract: all three routes share one turn,
    // and abandoning the response must not release work that still owns that turn.
    async fn picker_admission_case(first_route: PickerRead, deadline: bool) -> usize {
        use hylla_test_support::fixtures::{make_changeset, make_many_nodes};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;

        let (state, storage, _dir) = state().await;
        let state = Arc::new(state);
        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 257, 1),
            ))
            .await
            .expect("real SQLite fixture");
        // Accepted controls also prove the fixture and all native routes before contention.
        for route in [PickerRead::Graph, PickerRead::Stats, PickerRead::Coverage] {
            tokio::time::timeout(Duration::from_secs(2), picker_read_control(&state, route))
                .await
                .expect("accepted native control bound")
                .expect("accepted native control");
        }

        let requests = Arc::new(AtomicUsize::new(0));
        let operations = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let (finished_tx, finished_rx) = mpsc::channel();
        storage.set_read_test_hook(Some(Arc::new({
            let requests = Arc::clone(&requests);
            let operations = Arc::clone(&operations);
            move |inside| {
                if !inside {
                    requests.fetch_add(1, Ordering::SeqCst);
                } else if operations.fetch_add(1, Ordering::SeqCst) == 0 {
                    // A finite rescue works even if the async owner panics or disappears.
                    let _receiver_gone = entered_tx.send(());
                    let released = release_rx
                        .lock()
                        .expect("release receiver")
                        .recv_timeout(Duration::from_secs(5));
                    let _receiver_gone = finished_tx.send(released.is_ok());
                }
            }
        })));

        let workers_before_first = state.picker_workers_created.load(Ordering::SeqCst);
        let first_state = Arc::clone(&state);
        let mut first = tokio::spawn(async move {
            if deadline {
                tokio::time::timeout(
                    Duration::from_millis(100),
                    picker_read_control(&first_state, first_route),
                )
                .await
                .is_err()
            } else {
                picker_read_control(&first_state, first_route).await.is_ok()
            }
        });
        let entered = entered_rx.recv_timeout(Duration::from_secs(2));
        let workers_with_first = state.picker_workers_created.load(Ordering::SeqCst);
        let abandonment = if deadline {
            tokio::time::timeout(Duration::from_secs(2), &mut first)
                .await
                .map(|result| matches!(result, Ok(true)))
        } else {
            first.abort();
            tokio::time::timeout(Duration::from_secs(2), &mut first)
                .await
                .map(|result| result.is_err_and(|error| error.is_cancelled()))
        };

        let routes = match first_route {
            PickerRead::Graph => [PickerRead::Stats, PickerRead::Coverage, PickerRead::Graph],
            PickerRead::Stats => [PickerRead::Coverage, PickerRead::Graph, PickerRead::Stats],
            PickerRead::Coverage => [PickerRead::Graph, PickerRead::Stats, PickerRead::Coverage],
        };
        let (attempt_tx, attempt_rx) = mpsc::channel();
        let contender = |route| {
            let attempt_tx = attempt_tx.clone();
            let state = Arc::clone(&state);
            async move {
                let _receiver_gone = attempt_tx.send(route);
                picker_read_control(&state, route).await
            }
        };
        let mut second = Box::pin(contender(routes[0]));
        let mut third = Box::pin(contender(routes[1]));
        let mut fourth = Box::pin(contender(routes[2]));
        let second_poll = futures_util::poll!(&mut second);
        let third_poll = futures_util::poll!(&mut third);
        let fourth_poll = futures_util::poll!(&mut fourth);
        let attempts = (0..3)
            .map(|_| attempt_rx.recv_timeout(Duration::from_secs(1)))
            .collect::<Vec<_>>();
        let requests_while_held = requests.load(Ordering::SeqCst);
        let workers_while_held = state.picker_workers_created.load(Ordering::SeqCst);
        // Release BEFORE any assertion or join, including setup/liveness assertions.
        let released = release_tx.send(());
        let finished = finished_rx.recv_timeout(Duration::from_secs(2));
        if abandonment.is_err() {
            first.abort();
            let _cancelled_first = first.await;
        }
        // Every queued route must keep polling: an earlier waiter can own the
        // connection turn needed by a later read of another route.
        let (second_result, third_result, fourth_result) = tokio::join!(
            async move {
                match second_poll {
                    std::task::Poll::Ready(value) => Ok(value),
                    std::task::Poll::Pending => {
                        tokio::time::timeout(Duration::from_secs(2), second).await
                    }
                }
            },
            async move {
                match third_poll {
                    std::task::Poll::Ready(value) => Ok(value),
                    std::task::Poll::Pending => {
                        tokio::time::timeout(Duration::from_secs(2), third).await
                    }
                }
            },
            async move {
                match fourth_poll {
                    std::task::Poll::Ready(value) => Ok(value),
                    std::task::Poll::Pending => {
                        tokio::time::timeout(Duration::from_secs(2), fourth).await
                    }
                }
            },
        );
        storage.set_read_test_hook(None);
        // A cancelled read can leave a started blocking chunk behind. Taking
        // the same connection turn proves those chunks released it before panic.
        let drained = tokio::time::timeout(
            Duration::from_secs(2),
            storage.graph_head(Some(Scope::Artifact(artifact))),
        )
        .await;
        assert!(
            entered.is_ok(),
            "phase=first_read_enter first={first_route:?} deadline={deadline} result={entered:?}"
        );
        assert_eq!(
            workers_with_first,
            workers_before_first + 1,
            "first holder did not create exactly one observed worker: {first_route:?}"
        );
        assert_eq!(
            workers_while_held, workers_with_first,
            "queued callers created workers while SQLite was held: first={first_route:?} deadline={deadline}"
        );
        assert!(
            matches!(abandonment, Ok(true)),
            "phase=outer_abandonment first={first_route:?} deadline={deadline} result={abandonment:?}"
        );
        assert!(
            attempts.iter().all(Result::is_ok),
            "a contender never attempted admission"
        );
        assert!(released.is_ok());
        assert_eq!(
            finished.expect("blocking read did not finish"),
            true,
            "read needed its finite rescue instead of explicit release"
        );
        assert!(
            matches!(drained, Ok(Ok(_))),
            "phase=cleanup_connection_turn first={first_route:?} deadline={deadline} result={drained:?}"
        );
        for (route, result) in routes
            .into_iter()
            .zip([second_result, third_result, fourth_result])
        {
            assert!(
                matches!(result, Ok(Ok(()))),
                "phase=post_release_contender first={first_route:?} deadline={deadline} route={route:?} result={result:?}"
            );
        }
        for route in routes {
            tokio::time::timeout(Duration::from_secs(2), picker_read_control(&state, route))
                .await
                .expect("post-release native control bound")
                .expect("post-release native control");
        }
        eprintln!(
            "phase=admission_observation first={first_route:?} deadline={deadline} contenders={routes:?} requests_while_held={requests_while_held}"
        );
        requests_while_held
    }

    fn registered_query() -> GraphViewQuery {
        GraphViewQuery {
            scope: Scope::Artifact(
                ArtifactRef::new("native/picker-admission", "main").expect("artifact"),
            ),
            kinds: Vec::new(),
            include_concept_groups: false,
        }
    }

    #[tokio::test]
    async fn graph_registration_lease_retry_and_window_cleanup() {
        use std::time::Duration;
        let (state, _storage, _dir) = state().await;
        state
            .settings
            .seed_default_graph_reads()
            .await
            .expect("seed lease");
        let window = GraphReadOwner::Window("graph-test".into());
        let other = GraphReadOwner::Window("other-test".into());
        register_graph_read(&state, "retry".into(), window.clone())
            .await
            .expect("register");
        let (deadline, signal) = {
            let requests = state.graph_requests.0.lock().expect("registry");
            let request = requests.get("retry").expect("entry");
            (
                request.deadline,
                request.context.cancellation_signal().subscribe(),
            )
        };
        register_graph_read(&state, "retry".into(), window.clone())
            .await
            .expect("retry ack");
        assert_eq!(
            state.graph_requests.0.lock().expect("registry")["retry"].deadline,
            deadline
        );
        assert!(state
            .graph_requests
            .register_owned("retry".into(), other.clone(), Duration::from_millis(1))
            .is_err());
        assert!(state
            .graph_requests
            .register_owned(
                "retry".into(),
                GraphReadOwner::Remote(7),
                Duration::from_millis(1)
            )
            .is_err());
        assert!(cancel_graph_read(&state, "retry", &other).is_err());
        assert!(state
            .graph_requests
            .start_owned("retry".into(), &other)
            .is_err());
        release_graph_window(&state, "other-test").expect("unrelated window");
        assert!(!*signal.borrow());
        release_graph_window(&state, "graph-test").expect("destroyed window");
        assert!(*signal.borrow(), "retry must preserve the original context");
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        cancel_graph_read(&state, "retry", &window).expect("repeat cancel");

        // Test-declared short lease, not a product timeout or cap.
        state
            .graph_requests
            .register_owned("expires".into(), window.clone(), Duration::from_millis(5))
            .expect("short lease");
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if !state
                    .graph_requests
                    .0
                    .lock()
                    .expect("registry")
                    .contains_key("expires")
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("unstarted lease cleanup");
        assert!(state
            .graph_requests
            .start_owned("expires".into(), &window)
            .is_err());
        assert_eq!(
            state
                .picker_workers_created
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        state
            .settings
            .setting_delete(hylla_settings::GRAPH_READS_KEY)
            .await
            .expect("remove policy");
        assert!(
            register_graph_read(&state, "missing".into(), window.clone())
                .await
                .is_err()
        );
        state
            .settings
            .setting_set(
                hylla_settings::GRAPH_READS_KEY,
                &serde_json::json!({"registration_lease_ms":0}),
            )
            .await
            .expect("bad policy");
        assert!(register_graph_read(&state, "corrupt".into(), window)
            .await
            .is_err());
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
    }

    #[tokio::test]
    async fn graph_page_reload_cleanup_helper_removes_unstarted_registration() {
        use std::sync::atomic::Ordering;
        let (state, _storage, _dir) = state().await;
        state
            .settings
            .seed_default_graph_reads()
            .await
            .expect("seed lease");
        let owner = GraphReadOwner::Window("reload-graph".into());
        register_graph_read(&state, "reload".into(), owner.clone())
            .await
            .expect("register");
        let signal = state.graph_requests.0.lock().expect("registry")["reload"]
            .context
            .cancellation_signal()
            .subscribe();
        release_graph_window(&state, "other-page").expect("unrelated page cleanup");
        assert!(!*signal.borrow());
        assert!(state
            .graph_requests
            .0
            .lock()
            .expect("registry")
            .contains_key("reload"));
        release_graph_window(&state, "reload-graph").expect("page cleanup helper");
        assert!(
            *signal.borrow(),
            "page cleanup must cancel the original context"
        );
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert!(
            owned_graph_view(&state, registered_query(), "reload".into(), &owner)
                .await
                .is_err()
        );
        assert_eq!(state.picker_workers_created.load(Ordering::SeqCst), 0);
        release_graph_window(&state, "reload-graph").expect("repeat page cleanup");
        register_graph_read(&state, "reload-control".into(), owner.clone())
            .await
            .expect("new page registration");
        owned_graph_view(&state, registered_query(), "reload-control".into(), &owner)
            .await
            .expect("real SQLite control");
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(state.picker_workers_created.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn graph_registration_started_admission_wait_never_expires() {
        use std::time::Duration;
        let (state, _storage, _dir) = state().await;
        let window = GraphReadOwner::Window("waiting-graph".into());
        let turn = Arc::clone(&state.picker_reads)
            .acquire_owned()
            .await
            .expect("hold admission");
        state
            .graph_requests
            .register_owned("waiting".into(), window.clone(), Duration::from_millis(5))
            .expect("lease");
        let mut read = Box::pin(owned_graph_view(
            &state,
            registered_query(),
            "waiting".into(),
            &window,
        ));
        assert!(tokio::time::timeout(Duration::from_millis(20), &mut read)
            .await
            .is_err());
        assert!(state.graph_requests.0.lock().expect("registry")["waiting"].started);
        state
            .graph_requests
            .register_owned("waiting".into(), window.clone(), Duration::from_millis(5))
            .expect("started retry ack");
        assert!(state
            .graph_requests
            .start_owned("waiting".into(), &window)
            .is_err());
        release_graph_window(&state, "waiting-graph").expect("destroy window");
        assert!(tokio::time::timeout(Duration::from_secs(2), read)
            .await
            .expect("cancel bound")
            .is_err());
        assert_eq!(
            state.picker_reads.available_permits(),
            0,
            "owner cleanup cannot release another permit"
        );
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(
            state
                .picker_workers_created
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        drop(turn);
        state
            .graph_requests
            .register("control".into())
            .expect("control");
        registered_graph_view_impl(&state, registered_query(), "control".into())
            .await
            .expect("real SQLite control");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_registration_cancel_before_read_removes_entry_without_worker() {
        let (state, _storage, _dir) = state().await;
        state
            .graph_requests
            .register("before-read".into())
            .expect("register");
        state
            .graph_requests
            .register("before-read".into())
            .expect("idempotent registration");
        assert!(state.graph_requests.register(" ".into()).is_err());
        state
            .graph_requests
            .cancel("before-read")
            .expect("cancel registered read");
        state
            .graph_requests
            .cancel("before-read")
            .expect("idempotent cancel");
        assert!(
            registered_graph_view_impl(&state, registered_query(), "before-read".into())
                .await
                .is_err()
        );
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(
            state
                .picker_workers_created
                .load(std::sync::atomic::Ordering::SeqCst),
            0
        );
        state
            .graph_requests
            .register("control".into())
            .expect("register control");
        registered_graph_view_impl(&state, registered_query(), "control".into())
            .await
            .expect("real SQLite control");
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(
            state
                .picker_workers_created
                .load(std::sync::atomic::Ordering::SeqCst),
            1
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_registration_explicit_cancel_queued_has_no_worker() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        let (state, _storage, _dir) = state().await;
        let state = Arc::new(state);
        let turn = Arc::clone(&state.picker_reads)
            .acquire_owned()
            .await
            .expect("hold admission");
        state
            .graph_requests
            .register("queued".into())
            .expect("register");
        let mut read = Box::pin(registered_graph_view_impl(
            &state,
            registered_query(),
            "queued".into(),
        ));
        assert!(tokio::time::timeout(Duration::from_millis(30), &mut read)
            .await
            .is_err());
        assert!(state.graph_requests.start("queued".into()).is_err());
        state
            .graph_requests
            .cancel("queued")
            .expect("explicit cancel");
        assert!(tokio::time::timeout(Duration::from_secs(2), read)
            .await
            .expect("cancel bound")
            .is_err());
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(state.picker_workers_created.load(Ordering::SeqCst), 0);
        drop(turn);
        state
            .graph_requests
            .register("control".into())
            .expect("register control");
        registered_graph_view_impl(&state, registered_query(), "control".into())
            .await
            .expect("real SQLite control");
        assert_eq!(state.picker_workers_created.load(Ordering::SeqCst), 1);
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_registration_explicit_cancel_running_retains_turn_until_drain() {
        graph_registration_running_cleanup(false).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_registration_window_destroyed_running_retains_turn_until_drain() {
        graph_registration_running_cleanup(true).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_page_reload_cleanup_helper_cancels_context_and_drains_held_sqlite() {
        graph_registration_running_cleanup(true).await;
    }

    async fn graph_registration_running_cleanup(window_destroyed: bool) {
        use hylla_test_support::fixtures::{make_changeset, make_many_nodes};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;
        let (state, storage, _dir) = state().await;
        let state = Arc::new(state);
        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 257, 1),
            ))
            .await
            .expect("SQLite fixture");
        picker_read_control(&state, PickerRead::Graph)
            .await
            .expect("accepted identities control");
        let requests = Arc::new(AtomicUsize::new(0));
        let operations = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        storage.set_read_test_hook(Some(Arc::new({
            let requests = Arc::clone(&requests);
            let operations = Arc::clone(&operations);
            move |inside| {
                if !inside {
                    requests.fetch_add(1, Ordering::SeqCst);
                } else if operations.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _receiver_gone = entered_tx.send(());
                    release_rx
                        .lock()
                        .expect("release receiver")
                        .recv_timeout(Duration::from_secs(5))
                        .expect("release held SQLite chunk");
                }
            }
        })));
        let owner = GraphReadOwner::Window("held-graph".into());
        state
            .graph_requests
            .register_owned("running".into(), owner.clone(), Duration::from_secs(30))
            .expect("register");
        let signal = state.graph_requests.0.lock().expect("registry")["running"]
            .context
            .cancellation_signal()
            .subscribe();
        let owner_state = Arc::clone(&state);
        let read = tokio::spawn(async move {
            owned_graph_view(&owner_state, registered_query(), "running".into(), &owner).await
        });
        let entered = entered_rx.recv_timeout(Duration::from_secs(2));
        if window_destroyed {
            release_graph_window(&state, "held-graph").expect("destroyed window cleanup");
        } else {
            state
                .graph_requests
                .cancel_owned("running", &GraphReadOwner::Window("held-graph".into()))
                .expect("explicit running cancel");
        }
        let context_cancelled = *signal.borrow();
        let cancelled = tokio::time::timeout(Duration::from_secs(2), read).await;
        let retained_turn = state.picker_reads.available_permits() == 0;
        let retained_entry = state
            .graph_requests
            .0
            .lock()
            .expect("registry")
            .contains_key("running");
        let release = release_tx.send(());
        let turn = tokio::time::timeout(
            Duration::from_secs(2),
            Arc::clone(&state.picker_reads).acquire_owned(),
        )
        .await;
        let drained = tokio::time::timeout(
            Duration::from_secs(2),
            storage.graph_head(Some(Scope::Artifact(artifact))),
        )
        .await;
        let counts = (
            requests.load(Ordering::SeqCst),
            operations.load(Ordering::SeqCst),
        );
        storage.set_read_test_hook(None);
        assert!(entered.is_ok(), "chunk never entered: {entered:?}");
        assert!(
            context_cancelled,
            "cleanup did not cancel the original read context"
        );
        assert!(
            matches!(cancelled, Ok(Ok(Err(_)))),
            "cancel did not settle: {cancelled:?}"
        );
        assert!(
            retained_turn,
            "cancel freed admission before SQLite drained"
        );
        assert!(retained_entry, "registry forgot a still-running worker");
        assert!(release.is_ok());
        assert!(matches!(turn, Ok(Ok(_))));
        assert!(matches!(drained, Ok(Ok(_))));
        assert!(state.graph_requests.0.lock().expect("registry").is_empty());
        assert_eq!(
            counts,
            (2, 2),
            "cancelled graph read beyond held chunk and cleanup"
        );
        drop(turn);
        picker_read_control(&state, PickerRead::Graph)
            .await
            .expect("post-cancel identities control");
    }

    /// Abandoning an admitted graph must stop its remaining adapter reads, not
    /// only discard the response while a detached worker drains the graph.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn graph_native_abandonment_stops_after_the_held_sqlite_chunk() {
        use hylla_test_support::fixtures::{make_changeset, make_many_nodes};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{mpsc, Mutex};
        use std::time::Duration;

        let (state, storage, _dir) = state().await;
        let state = Arc::new(state);
        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 257, 1),
            ))
            .await
            .expect("real SQLite fixture spanning two node chunks");
        tokio::time::timeout(
            Duration::from_secs(2),
            picker_read_control(&state, PickerRead::Graph),
        )
        .await
        .expect("accepted control bound")
        .expect("accepted control checks all 257 node identities");

        let requests = Arc::new(AtomicUsize::new(0));
        let operations = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let (released_tx, released_rx) = mpsc::channel();
        storage.set_read_test_hook(Some(Arc::new({
            let requests = Arc::clone(&requests);
            let operations = Arc::clone(&operations);
            move |inside| {
                if !inside {
                    requests.fetch_add(1, Ordering::SeqCst);
                } else if operations.fetch_add(1, Ordering::SeqCst) == 0 {
                    let _receiver_gone = entered_tx.send(());
                    let released = release_rx
                        .lock()
                        .expect("release receiver")
                        .recv_timeout(Duration::from_secs(5));
                    let _receiver_gone = released_tx.send(released.is_ok());
                }
            }
        })));
        let owner_state = Arc::clone(&state);
        let mut owner =
            tokio::spawn(async move { picker_read_control(&owner_state, PickerRead::Graph).await });
        let entered = entered_rx.recv_timeout(Duration::from_secs(2));
        let requests_before_abort = requests.load(Ordering::SeqCst);
        owner.abort();
        let abandoned = tokio::time::timeout(Duration::from_secs(2), &mut owner).await;
        // Release before assertions; a broken cancellation path must not hang cleanup.
        let release_sent = release_tx.send(());
        let released = released_rx.recv_timeout(Duration::from_secs(2));
        // This turn follows the abandoned worker, if it retained admission.
        let turn = tokio::time::timeout(
            Duration::from_secs(2),
            Arc::clone(&state.picker_reads).acquire_owned(),
        )
        .await;
        let drained = tokio::time::timeout(
            Duration::from_secs(2),
            storage.graph_head(Some(Scope::Artifact(artifact))),
        )
        .await;
        // graph_head uses with_read too; exclude that explicit cleanup request.
        let requests_after_drain = requests.load(Ordering::SeqCst);
        let operations_after_drain = operations.load(Ordering::SeqCst);
        storage.set_read_test_hook(None);
        let admission_drained = matches!(&turn, Ok(Ok(_)));
        drop(turn);
        let accepted_after = tokio::time::timeout(
            Duration::from_secs(2),
            picker_read_control(&state, PickerRead::Graph),
        )
        .await;

        assert!(
            entered.is_ok(),
            "first SQLite chunk never entered: {entered:?}"
        );
        assert_eq!(
            requests_before_abort, 1,
            "owner was not held on its first read"
        );
        assert!(
            matches!(abandoned, Ok(Err(ref error)) if error.is_cancelled()),
            "native owner did not abort: {abandoned:?}"
        );
        assert!(
            release_sent.is_ok(),
            "held operation lost its release channel"
        );
        assert!(
            admission_drained,
            "abandoned worker did not release native admission"
        );
        assert_eq!(
            released.expect("held hook did not return"),
            true,
            "finite rescue fired"
        );
        assert!(
            matches!(drained, Ok(Ok(_))),
            "connection did not drain: {drained:?}"
        );
        assert!(
            matches!(accepted_after, Ok(Ok(()))),
            "post-abort control failed: {accepted_after:?}"
        );
        assert_eq!(
            (requests_after_drain, operations_after_drain),
            (2, 2),
            "abandoned native graph issued more than its held chunk plus the explicit cleanup read"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn picker_native_admission_survives_outer_abandonment() {
        let mut observations = Vec::new();
        for route in [PickerRead::Graph, PickerRead::Stats, PickerRead::Coverage] {
            observations.push(picker_admission_case(route, false).await);
        }
        assert_eq!(
            observations,
            [1, 1, 1],
            "graph/stats/coverage admitted another request while abandoned work still ran"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn picker_native_admission_survives_transport_deadline() {
        let mut observations = Vec::new();
        for route in [PickerRead::Graph, PickerRead::Stats, PickerRead::Coverage] {
            observations.push(picker_admission_case(route, true).await);
        }
        assert_eq!(
            observations,
            [1, 1, 1],
            "graph/stats/coverage admitted another request after the response deadline"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn picker_native_admission_cancels_queued_waiters_without_leaking() {
        use hylla_test_support::fixtures::{make_changeset, make_many_nodes};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        let (state, storage, _dir) = state().await;
        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 257, 1),
            ))
            .await
            .expect("real SQLite fixture");
        for route in [PickerRead::Graph, PickerRead::Stats, PickerRead::Coverage] {
            let requests = Arc::new(AtomicUsize::new(0));
            storage.set_read_test_hook(Some(Arc::new({
                let requests = Arc::clone(&requests);
                move |inside| {
                    if !inside {
                        requests.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })));
            let workers_before_control = state.picker_workers_created.load(Ordering::SeqCst);
            let accepted =
                tokio::time::timeout(Duration::from_secs(2), picker_read_control(&state, route))
                    .await;
            let workers_after_control = state.picker_workers_created.load(Ordering::SeqCst);
            let expected_requests = requests.swap(0, Ordering::SeqCst);
            assert!(
                matches!(accepted, Ok(Ok(()))),
                "accepted control failed: {route:?}"
            );
            assert!(
                expected_requests > 0,
                "accepted control was vacuous: {route:?}"
            );
            // Own the production admission turn without blocking a SQLite thread.
            let holder = Arc::clone(&state.picker_reads)
                .acquire_owned()
                .await
                .expect("holder turn");
            let attempted = AtomicUsize::new(0);
            let mut waiter = Box::pin(async {
                attempted.fetch_add(1, Ordering::SeqCst);
                picker_read_control(&state, route).await
            });
            let queued = futures_util::poll!(&mut waiter).is_pending();
            let waiter_attempts = attempted.load(Ordering::SeqCst);
            let before_cancel = requests.load(Ordering::SeqCst);
            let workers_before_cancel = state.picker_workers_created.load(Ordering::SeqCst);
            drop(waiter);
            let mut third = Box::pin(picker_read_control(&state, route));
            let third_poll = futures_util::poll!(&mut third);
            let third_queued = third_poll.is_pending();
            let after_cancel = requests.load(Ordering::SeqCst);
            let workers_after_cancel = state.picker_workers_created.load(Ordering::SeqCst);
            // Release before assertions so even a broken admission guard is rescued.
            drop(holder);
            let third_result = match third_poll {
                std::task::Poll::Ready(result) => Ok(result),
                std::task::Poll::Pending => {
                    tokio::time::timeout(Duration::from_secs(2), third).await
                }
            };
            let accepted_requests = requests.load(Ordering::SeqCst);
            storage.set_read_test_hook(None);
            let drained = tokio::time::timeout(
                Duration::from_secs(2),
                storage.graph_head(Some(Scope::Artifact(artifact.clone()))),
            )
            .await;
            assert_eq!(
                workers_after_control,
                workers_before_control + 1,
                "accepted control did not create exactly one observed worker: {route:?}"
            );
            assert_eq!(
                workers_before_cancel, workers_after_control,
                "queued waiter created a worker: {route:?}"
            );
            assert_eq!(
                workers_after_cancel, workers_after_control,
                "contender created a worker while admission was held: {route:?}"
            );
            assert_eq!(waiter_attempts, 1, "waiter was never polled: {route:?}");
            assert!(
                queued && third_queued,
                "requests bypassed occupied turn: {route:?}"
            );
            assert_eq!(before_cancel, 0, "queued waiter entered storage: {route:?}");
            assert_eq!(after_cancel, 0, "cancelled waiter admitted work: {route:?}");
            assert!(
                matches!(third_result, Ok(Ok(()))),
                "contender stalled: {route:?} {third_result:?}"
            );
            assert_eq!(
                accepted_requests, expected_requests,
                "cancelled waiter ran or accepted control was vacuous: {route:?}"
            );
            assert!(
                matches!(drained, Ok(Ok(_))),
                "connection did not drain: {route:?}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn picker_native_admission_joins_stats_and_coverage() {
        use hylla_test_support::fixtures::{make_changeset, make_many_nodes};
        use std::time::Duration;

        let (state, storage, _dir) = state().await;
        let artifact = ArtifactRef::new("native/picker-admission", "main").expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                make_many_nodes(&artifact, 257, 1),
            ))
            .await
            .expect("real SQLite fixture");
        let result = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(
                picker_read_control(&state, PickerRead::Stats),
                picker_read_control(&state, PickerRead::Coverage),
            )
        })
        .await;
        assert!(
            matches!(result, Ok((Ok(()), Ok(())))),
            "picker pair stalled: {result:?}"
        );
    }

    #[cfg(feature = "wdio")]
    #[tokio::test]
    async fn graph_diagnostic_command_correlates_concurrent_requests() {
        use tauri::Manager as _;

        let (state, _storage, _dir) = state().await;
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("test host");
        app.manage(state);
        let query = GraphViewQuery {
            scope: Scope::Artifact(
                ArtifactRef::new("diagnostic/control", "main").expect("artifact"),
            ),
            kinds: Vec::new(),
            include_concept_groups: false,
        };
        let (first, second) = tokio::join!(
            hylla_graph_view_diagnostic(app.state::<HyllaState>(), query.clone(), 17),
            hylla_graph_view_diagnostic(app.state::<HyllaState>(), query, 29),
        );
        for (reply, request_id) in [(first, 17), (second, 29)] {
            let reply = reply.expect("diagnostic command");
            assert_eq!(reply.request_id, request_id);
            assert_eq!(reply.phases.len(), 13);
            assert_eq!(reply.phases[0].phase, "picker_read_entry");
            assert_eq!(reply.phases[1].phase, "picker_read_acquired");
            assert_eq!(reply.phases[11].phase, "api_return");
            assert_eq!(reply.phases[11].nodes, 0);
            assert_eq!(reply.phases[12].phase, "picker_read_return");
            assert_eq!(reply.view.nodes.len(), 0);
            assert_eq!(reply.view.edges.len(), 0);
        }
    }

    /// Acceptance (a): `build_state_with(Some(base))` twice sequentially, with an
    /// on-disk write between the two, and the second open reads the first
    /// session's persisted corpus write — proving the seam is real on-disk
    /// SQLite, not `open_in_memory`. The between-write goes through a direct
    /// `SqliteStorage` handle (not the `FeApi`) because `FeApi` has no cheap
    /// non-ingest corpus write path.
    #[tokio::test]
    async fn build_state_with_persists_corpus_writes_across_sequential_reopens() {
        assert_hermetic_env_unset();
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
            let storage = SqliteStorage::open_local(&dirs.corpus_db.path)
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
                        split_label: None,
                        structural_only: false,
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

    /// The launch is the only caller that moves a saved whole-app list on to
    /// this release's. Without it a phone given the whole app is refused on
    /// every screen a newer release adds, and nothing else says so.
    ///
    /// Driven through [`build_state_with`] on a real data directory, as a
    /// quit and relaunch is. A list the user cut down is left as written.
    #[tokio::test]
    async fn a_launch_moves_an_earlier_whole_app_list_to_this_release_and_keeps_an_edited_one() {
        assert_hermetic_env_unset();
        let earlier = serde_json::from_str::<Vec<Vec<String>>>(include_str!(
            "../../../crates/hylla-settings/seed/phone_link_full_app_previous.json"
        ))
        .expect("the earlier lists parse")
        .pop()
        .expect("an earlier list");
        let full = hylla_settings::shipped_full_app_commands().expect("list");
        let added = hylla_settings::full_app_missing(&earlier).expect("missing");
        assert!(
            !added.is_empty(),
            "the earlier list already holds everything, so nothing below can move"
        );
        let saved = |commands: Vec<String>| hylla_settings::PhoneLink {
            commands,
            ..hylla_settings::shipped_phone_link().expect("seed parses")
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let launch = || async { build_state_with(Some(base.clone())).await.expect("launch") };
        let held = |state: HyllaState| async move {
            state
                .settings
                .phone_link()
                .await
                .expect("read")
                .expect("a row")
                .commands
        };

        let first = launch().await;
        first
            .settings
            .phone_link_set(&saved(earlier.clone()))
            .await
            .expect("an earlier release's save");
        drop(first);
        let after_earlier = held(launch().await).await;

        let mut edited = earlier;
        edited.retain(|c| c != "fs_delete");
        let third = launch().await;
        third
            .settings
            .phone_link_set(&saved(edited.clone()))
            .await
            .expect("the user's edit");
        drop(third);
        let after_edited = held(launch().await).await;

        assert_eq!((after_earlier, after_edited), (full, edited));
    }

    /// Acceptance (b): a debug build resolves a `-dev`-suffixed root under the
    /// fed base, and `build_state_with` actually materializes both dbs there.
    #[tokio::test]
    async fn build_state_with_resolves_dev_suffixed_root_and_creates_both_dbs() {
        assert_hermetic_env_unset();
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

    /// The desktop seeds its own root's question link: a push from the dev
    /// app's root opens the dev phone app, from the installed app's root the
    /// stable one.
    #[tokio::test]
    async fn build_state_seeds_the_question_link_of_its_own_root() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");

        let state = build_state_with(Some(base)).await.expect("open");

        let want = match dirs.flavor() {
            hylla_config::DataFlavor::Stable => "hylla",
            hylla_config::DataFlavor::Dev => "hylla-dev",
        };
        let link = state
            .settings
            .question_link()
            .await
            .expect("read")
            .expect("seeded on launch");
        assert_eq!(link.scheme(), want);
    }

    /// A fresh install lists the shipped default workflow, and a reopen never reverts an edit.
    #[tokio::test]
    async fn build_state_with_seeds_the_shipped_workflow_and_keeps_an_edit() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        const SHIPPED_ID: &str = "plan-build-review";

        let state1 = build_state_with(Some(base.clone())).await.expect("open 1");
        let listed = state1.settings.workflow_list(None).await.expect("list");
        assert!(
            listed.items.iter().any(|w| w.id == SHIPPED_ID),
            "fresh install lacks {SHIPPED_ID}"
        );
        let mut row = state1
            .settings
            .workflow_get(SHIPPED_ID)
            .await
            .expect("read")
            .expect("seeded row");
        row.definition["name"] = serde_json::json!("my edited process");
        state1
            .settings
            .workflow_upsert(
                SHIPPED_ID,
                "my edited process",
                row.schema_version,
                &row.definition,
            )
            .await
            .expect("edit");
        drop(state1);

        let state2 = build_state_with(Some(base)).await.expect("open 2");
        let kept = state2
            .settings
            .workflow_get(SHIPPED_ID)
            .await
            .expect("read")
            .expect("row");
        assert_eq!(kept.name, "my edited process");
        assert_eq!(kept.definition["name"], "my edited process");
    }

    /// A launch over a kept language-server edit and a kept composite edit names both, so
    /// the launch can log them once its logger is up; a fresh install names none.
    #[tokio::test]
    async fn build_state_with_names_every_kept_edit() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");

        let fresh = build_state_with(Some(base.clone())).await.expect("open 1");
        assert_eq!(fresh.kept_edits(), [] as [String; 0]);
        fresh
            .settings
            .lsp_set(&hylla_settings::LspServer {
                language: "rust".into(),
                command: "rust-analyzer".into(),
                args: vec![],
                root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
                install_hint: None,
            })
            .await
            .expect("edit rust");
        fresh
            .settings
            .composite_upsert("judge", &serde_json::json!({"mine": true}))
            .await
            .expect("edit judge");
        drop(fresh);

        let reopened = build_state_with(Some(base)).await.expect("open 2");
        assert_eq!(
            reopened.kept_edits(),
            ["workflow_composites/judge", "lsp_servers/rust"]
        );
    }

    /// An EXPLICIT cascade for the injected `build_state_from` tests: no
    /// process env is read or mutated, so the layer stack under test is exactly
    /// what the test declares.
    fn explicit_cascade(toml: &str) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(
            Layer::defaults(hylla_config::WEIGHTS_DEFAULTS_TOML).expect("shipped weights layer"),
        );
        cascade.push(
            Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
                .expect("shipped storage-write layer"),
        );
        cascade.push(Layer::defaults(toml).expect("valid toml"));
        cascade
    }

    const STORAGE_WRITE_ENV_NAMES: [&str; 4] = [
        "HYLLA_STORAGE__WRITE__BUSY_TIMEOUT_MS",
        "HYLLA_STORAGE__WRITE__MAX_ATTEMPTS",
        "HYLLA_STORAGE__WRITE__BASE_BACKOFF_MS",
        "HYLLA_STORAGE__WRITE__MAX_BACKOFF_MS",
    ];

    /// The shell's own production stack carries the shipped `storage.write.*`
    /// definition: resolving it off [`build_cascade`] needs no declaration.
    #[test]
    fn build_cascade_resolves_the_shipped_write_contention_definition() {
        for name in STORAGE_WRITE_ENV_NAMES {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
        let mut shipped = Cascade::new();
        shipped.push(Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML).expect("def"));
        assert_eq!(
            resolve_write_contention(&build_cascade()).expect("production stack resolves"),
            resolve_write_contention(&shipped).expect("definition resolves"),
        );
    }

    /// Every shipped definition the command line's serve loads, the desktop
    /// loads too, key for key, so no call here fails on a key the serve has.
    #[test]
    fn every_shipped_definition_the_serve_loads_is_loaded_here() {
        let cascade = build_cascade();
        for toml in hylla_config::SHIPPED_DEFAULTS_TOML {
            let layer = Layer::defaults(toml).expect("a shipped definition");
            for key in layer.keys() {
                cascade
                    .resolve_raw(key)
                    .unwrap_or_else(|e| panic!("the desktop lacks {key}: {e}"));
            }
        }
    }

    /// The corpus the shell writes through latches the DECLARED policy.
    #[tokio::test]
    async fn the_corpus_latches_the_declared_write_contention_policy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade = explicit_cascade(
            "[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n[storage.write]\nbusy_timeout_ms = 1234\nmax_attempts = 3\nbase_backoff_ms = 7\nmax_backoff_ms = 70\n",
        );
        let dirs = resolve_data_dirs(&cascade, Some(base.as_path())).expect("resolve");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("root");
        let embedding_dim =
            models::resolve_optional_embedding_dim(&cascade, EMBED_CONTENT_ALGO).expect("width");
        let write_contention = resolve_write_contention(&cascade).expect("declared policy");
        let storage = open_corpus(&dirs, embedding_dim.as_ref(), write_contention)
            .await
            .expect("open corpus");
        assert_eq!(
            storage.write_contention(),
            Some(hylla_storage_sqlite::WriteContention::from_millis(1234, 3, 7, 70).unwrap())
        );
    }

    /// An incoherent policy refuses through the production entry point before
    /// this call creates the data root.
    #[tokio::test]
    async fn build_state_from_refuses_an_invalid_write_contention_before_creating_any_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade = explicit_cascade(
            "[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n[storage.write]\nmax_attempts = 0\n",
        );
        let dirs = resolve_data_dirs(&cascade, Some(base.as_path())).expect("resolve");
        let err = match build_state_from(cascade, Some(base)).await {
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
        assert!(!dirs.root.path.exists(), "this call created no data root");
    }

    /// Path overrides that would redirect this shell's state out of the test
    /// sandbox and into ambient state.
    const HERMETIC_PATH_ENV_NAMES: [&str; 2] = ["HYLLA_DATA_DIR", "HYLLA_STORAGE__DB_PATH"];

    /// The ambient env vars that can change what [`build_cascade`]'s
    /// `Layer::from_env` feeds this shell's startup: the width probe set the
    /// config authority actually reads (including the BARE `models.embed_content`
    /// key, where a legacy scalar is a loud migrate error rather than absence)
    /// plus [`HERMETIC_PATH_ENV_NAMES`].
    ///
    /// Derived through `Layer::from_env`'s own uppercase `HYLLA_` + `__`
    /// projection: LOCKING the env authority boundary requires covering whatever
    /// the authority currently probes, and a duplicated list stops doing that on
    /// the next leaf.
    fn hermetic_env_names() -> Vec<String> {
        models::algo_probe_keys(EMBED_CONTENT_ALGO)
            .expect("the algo id is canonical")
            .into_iter()
            .map(|key| {
                format!(
                    "{}{}",
                    hylla_config::layers::ENV_PREFIX,
                    key.to_ascii_uppercase().replace('.', "__")
                )
            })
            .chain(
                HERMETIC_PATH_ENV_NAMES
                    .iter()
                    .map(|name| (*name).to_owned()),
            )
            .collect()
    }

    /// Asserted, never forced — no test mutates the process env. Only the
    /// `build_state_with` tests need this: they alone go through
    /// `build_cascade`/`Layer::from_env`.
    fn assert_hermetic_env_unset() {
        for name in hermetic_env_names() {
            assert!(
                std::env::var_os(&name).is_none(),
                "{name} must be unset for this test to be hermetic"
            );
        }
    }

    /// A complete `embed_content` route declaring NO batch bound — the only
    /// source left for one is the shipped definition. Authless local provider:
    /// resolution constructs a client and never issues a request.
    const ROUTE_WITHOUT_A_BATCH_BOUND: &str = "[models.embed_content]\nmodel = \"ollama/nomic-embed-text\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\nfallback_policy = \"split\"\n\n[providers.ollama]\nbase_url = \"http://127.0.0.1:11434/v1\"\nauth_mode = \"none\"\ntimeout_ms = 30000\nconnect_timeout_ms = 5000\n";

    /// [`build_cascade`] reads the real process env, so an ambient batch
    /// declaration would answer for the shipped definition and falsify both
    /// tests below. Asserted, never forced.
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

    /// An ingest this shell serves plans a request off the SHIPPED definition
    /// when the operator declares no bound: the production cascade is the only
    /// batch source, and the resolver compiles no fallback.
    #[test]
    fn build_cascade_resolves_a_batch_bound_with_no_declaration() {
        assert_batch_env_unset();
        let mut cascade = build_cascade();
        cascade.push(Layer::defaults(ROUTE_WITHOUT_A_BATCH_BOUND).expect("valid route toml"));
        let corpus_dim = hylla_config::Resolved {
            value: std::num::NonZeroU32::new(8).expect("nonzero"),
            provenance: hylla_config::Provenance::Default,
        };
        resolve_content_embedding_runtime(&cascade, &corpus_dim)
            .expect("a route declaring no batch bound resolves through the shipped definition");
    }

    /// Precedence is the contract: the definition enters as a DEFAULTS layer, so
    /// a more-specific layer's bound wins and still names the layer that
    /// declared it.
    #[test]
    fn a_declared_batch_bound_outranks_the_shipped_definition() {
        assert_batch_env_unset();
        let mut cascade = build_cascade();
        cascade.push(
            hylla_config::settings_row_layer(std::iter::once((
                "embeddings.batch".to_owned(),
                serde_json::json!({ "max_batch_tokens": 7 }),
            )))
            .expect("the row projects"),
        );
        let resolved: hylla_config::Resolved<i64> = cascade
            .resolve("embeddings.batch.max_batch_tokens")
            .expect("a declared bound resolves");
        assert_eq!(resolved.value, 7);
        assert_eq!(
            resolved.provenance,
            hylla_config::Provenance::Settings("embeddings.batch".to_owned())
        );
    }

    /// E4C-1B0F: a configured width is resolved from the INJECTED cascade and
    /// configured BEFORE `ensure_schema`, so the on-disk index is built at that
    /// exact width — proved ENTIRELY through the production entry point:
    /// create at A=8, refuse a B=16 reopen with the exact two-hop typed error,
    /// then reopen at A=8 again (recovery + non-mutation), and finally read the
    /// on-disk width back off a raw handle.
    #[tokio::test]
    async fn build_state_from_configures_the_injected_width_before_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade_a = || {
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n")
        };
        let cascade_b =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 16\n");
        let dirs = resolve_data_dirs(&cascade_a(), Some(base.as_path())).expect("resolve");

        // A: creation through the production path.
        drop(
            build_state_from(cascade_a(), Some(base.clone()))
                .await
                .expect("open at width 8"),
        );

        // B: reopen at 16 through the SAME production path is refused with the
        // exact two-hop typed error — never an untyped "some error".
        let err = match build_state_from(cascade_b, Some(base.clone())).await {
            Err(err) => err,
            Ok(_) => panic!("a width-16 reopen of a width-8 corpus must be refused"),
        };
        let store = err
            .downcast_ref::<StoreOpenError>()
            .expect("hop 0: the refusal names the store");
        assert_eq!(store.path, dirs.corpus_db.path);
        let storage_err = store
            .source
            .downcast_ref::<hylla_storage::StorageError>()
            .expect("hop 1: typed StorageError");
        let source = match storage_err {
            hylla_storage::StorageError::Backend(source) => source,
            other => panic!("expected StorageError::Backend, got {other}"),
        };
        assert!(
            matches!(
                source.downcast_ref::<SqliteError>(),
                Some(SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                })
            ),
            "hop 2: expected VectorDimMismatch{{existing:8,configured:16}}, got {source}"
        );

        // The refusal neither mutated nor poisoned the corpus: the production
        // path reopens at A and succeeds.
        drop(
            build_state_from(cascade_a(), Some(base))
                .await
                .expect("reopen at width 8 after the refusal"),
        );

        // And the ON-DISK index really is width 8.
        let reopened = SqliteStorage::open_local(&dirs.corpus_db.path)
            .await
            .expect("reopen corpus");
        reopened
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("nonzero"))
            .expect("configure at the matching width");
        Storage::ensure_schema(&reopened)
            .await
            .expect("width-8 ensure_schema against a width-8 corpus");
        assert_eq!(
            Storage::vector(&reopened)
                .expect("a configured width exposes the vector capability")
                .dim()
                .get(),
            8
        );
    }

    /// A configured model with NO width fails LOUD (typed `MissingEmbeddingDim`)
    /// before THIS CALL creates the resolved root or either db — dimension
    /// resolution genuinely precedes this call's path creation/open (the temp
    /// base starts empty, so the post-assertions observe exactly that).
    #[tokio::test]
    async fn build_state_from_missing_width_fails_before_creating_any_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade = explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\n");
        let dirs = resolve_data_dirs(&cascade, Some(base.as_path())).expect("resolve");

        // `HyllaState` is not `Debug`, so match rather than `expect_err`.
        let err = match build_state_from(cascade, Some(base)).await {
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
        assert!(!dirs.root.path.exists(), "this call created no data root");
        assert!(
            !dirs.corpus_db.path.exists(),
            "this call created no corpus db"
        );
    }

    /// A DECLARED width whose route does not resolve still LAUNCHES: the shell's
    /// terminal, editor and git surfaces are unrelated to ingest, and an abort
    /// would print the cause only to stderr. The refusal is carried into the api
    /// and surfaces at the ingest that needs it.
    ///
    /// Independent oracle first: the SAME cascade is proven unresolvable through
    /// the shared resolver, so a route that quietly started resolving cannot
    /// leave this green for the wrong reason.
    #[tokio::test]
    async fn build_state_from_unresolvable_route_still_launches() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade =
            explicit_cascade("[models.embed_content]\nmodel = \"openai/e\"\nembedding_dim = 8\n");
        let dim = models::resolve_optional_embedding_dim(&cascade, EMBED_CONTENT_ALGO)
            .expect("width resolves")
            .expect("a width is declared");
        assert!(
            resolve_content_embedding_runtime(&cascade, &dim).is_err(),
            "this cascade must NOT resolve a runtime, or the launch below proves nothing"
        );

        let state = build_state_from(cascade, Some(base))
            .await
            .expect("an unresolvable route must not abort startup");
        drop(state);
    }

    /// No `models.embed_content` key at all = honestly vector-less: the state
    /// still builds through the production path, and no vector index was
    /// persisted at ANY width other than the one a later reopen picks.
    ///
    /// The observation is deliberately narrow. A reopened handle's own
    /// `Storage::vector()` is `None` purely because THAT handle configured no
    /// width, so it proves nothing about disk. What the on-disk state does
    /// answer, through existing public APIs, is the width guard: reopening at
    /// 16 and succeeding falsifies any persisted `node_embeddings` of width
    /// ≠ 16 — and nothing in this cascade could have written width 16.
    #[tokio::test]
    async fn build_state_from_absent_model_opens_vectorless() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let cascade = explicit_cascade("[storage]\nbackend = \"sqlite\"\n");
        let dirs = resolve_data_dirs(&cascade, Some(base.as_path())).expect("resolve");

        let state = build_state_from(cascade, Some(base)).await.expect("open");
        drop(state);

        let reopened = SqliteStorage::open_local(&dirs.corpus_db.path)
            .await
            .expect("reopen corpus");
        reopened
            .configure_embedding_dim(std::num::NonZeroU32::new(16).expect("nonzero"))
            .expect("configure");
        Storage::ensure_schema(&reopened)
            .await
            .expect("a width-16 reopen succeeds ⇒ no index of any other width was persisted");
        assert_eq!(
            Storage::vector(&reopened)
                .expect("the reopen configured a width")
                .dim()
                .get(),
            16
        );
    }

    /// A stored row that does not read refuses the launch naming the row and
    /// the command that clears it, each once.
    #[tokio::test]
    async fn a_broken_stored_row_refuses_with_the_command_that_clears_it() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create the data root");
        let db = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("open real settings.db");
        db.setting_set("explorer", &serde_json::json!({"protected_paths": "~/x"}))
            .await
            .expect("the raw row store takes any JSON");
        drop(db);

        let refusal = StartupError(
            build_cascade_with_settings(Some(base.as_path()))
                .await
                .expect_err("a broken row refuses"),
        )
        .to_string();
        let reset = format!(
            "HYLLA_DATA_DIR='{}' hylla settings reset explorer",
            dirs.root.path
        );
        assert!(
            refusal.starts_with("Hylla did not start.")
                && refusal.contains("\nexplorer: ")
                && refusal.matches("expected a sequence").count() == 1
                && refusal.contains(&reset),
            "{refusal}"
        );
    }

    /// THE ACCEPTANCE: a model declaration written through the shipped settings
    /// write path is HONOURED by app startup — the corpus index is built at that
    /// width — with no `HYLLA_MODELS__EMBED_CONTENT__*` variable set, which is
    /// the environment a Finder launch actually gets.
    ///
    /// Provenance is asserted, so a width arriving from any other layer fails
    /// this test rather than passing it. The width itself is read back off DISK
    /// through the production reopen guard: a mismatched reopen names the
    /// persisted width in its typed refusal, and a vector-less startup would
    /// have persisted no index for that reopen to collide with.
    #[tokio::test]
    async fn a_settings_db_model_row_is_honoured_at_app_startup() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");

        // The SAME canonical key + serialized DTO `hylla_settings_model_set`
        // writes; nothing here is a test-only storage shape.
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create the data root");
        let db = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("open real settings.db");
        db.setting_set(
            &hylla_settings::model_setting_key(EMBED_CONTENT_ALGO),
            &serde_json::to_value(models::AlgoModelSetting {
                model: "openai/text-embedding-3-small".to_owned(),
                reasoning_effort: None,
                max_input_tokens: None,
                max_batch_tokens: None,
                max_batch_items: None,
                max_batch_bytes: None,
                embedding_dim: Some(8),
                request_dimensions: None,
                tokenizer: None,
                fallback_policy: None,
                margin: None,
            })
            .expect("serialize the write DTO"),
        )
        .await
        .expect("write the model declaration");
        drop(db);

        let cascade = build_cascade_with_settings(Some(base.as_path()))
            .await
            .expect("compose the startup cascade");
        let resolved = models::resolve_optional_embedding_dim(&cascade, EMBED_CONTENT_ALGO)
            .expect("the declared width resolves")
            .expect("the settings.db row supplies a width");
        assert_eq!(
            resolved.provenance,
            hylla_config::Provenance::Settings("models.embed_content".to_owned()),
            "the width came from the settings.db row, not a defaults or env layer"
        );

        drop(
            build_state_with(Some(base))
                .await
                .expect("startup honours the declared width"),
        );

        let reopened = SqliteStorage::open_local(&dirs.corpus_db.path)
            .await
            .expect("reopen corpus");
        reopened
            .configure_embedding_dim(std::num::NonZeroU32::new(16).expect("nonzero"))
            .expect("configure at a mismatched width");
        let err = Storage::ensure_schema(&reopened)
            .await
            .expect_err("a width-16 reopen must collide with the persisted width-8 index");
        let source = match &err {
            hylla_storage::StorageError::Backend(source) => source,
            other => panic!("expected StorageError::Backend, got {other}"),
        };
        assert!(
            matches!(
                source.downcast_ref::<SqliteError>(),
                Some(SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                })
            ),
            "the on-disk index was built at the settings-declared width, got {source}"
        );
    }

    /// Invokes `hylla_list_artifacts`'s real logic against a real in-memory
    /// SQLite-backed `FeApi` — one command handler exercised end-to-end.
    #[tokio::test]
    async fn list_artifacts_command_reports_every_tracked_artifact_via_a_real_fe_api() {
        let (state, storage, _dir) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/tauri-shell-fixture", "main").unwrap();
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".to_string(),
                    latest_version: Snapshot::new(1),
                    split_label: None,
                    structural_only: false,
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
        let (state, storage, _dir) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/graph-head-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let before = graph_head_impl(&state, Some(scope.clone()))
            .await
            .expect("graph_head_impl before");
        assert_eq!(before, GraphHead::default(), "empty store = zero marker");

        // Content-embedded nodes are a property of the fixture bytes and the
        // language's declared unit rule: one node per declaration, and NOT the
        // file holding them — rust declares its file a container, whose bytes
        // already live in those declarations. Deriving the expectation here
        // keeps it moving with the fixture.
        let dir = tempfile::tempdir().expect("tempdir");
        let fixture: [(&str, &[&str]); 1] = [("lib.rs", &["alpha", "beta", "gamma"])];
        let mut expected_embedded: u64 = 0;
        for (file, decls) in fixture {
            let source: String = decls
                .iter()
                .map(|d| format!("fn {d}() -> i32 {{ 1 }}\n"))
                .collect();
            std::fs::write(dir.path().join(file), source).expect("write");
            expected_embedded += u64::try_from(decls.len()).expect("fixture count fits u64");
        }
        let repo = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        let summary = ingest_start_impl(
            &state,
            IngestRequest {
                repo,
                artifact,
                version: "0.0.1".into(),
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
            },
        )
        .await
        .expect("ingest_start_impl");

        // Embeddings LAND, not merely "the refusal stopped firing": the rows
        // are read back through the real vector index and counted against the
        // fixture-derived expectation, so the report is a second checked claim
        // rather than the oracle.
        let embedded = summary
            .embedded
            .expect("a declared runtime reports an embedded count");
        assert_eq!(
            embedded, expected_embedded,
            "the report must agree with the fixture, not define the answer"
        );
        let probe_k = u32::try_from(expected_embedded).expect("expected count fits u32") + 8;
        let hits = Storage::vector(storage.as_ref())
            .expect("configured width exposes vector capability")
            .top_k(
                &loopback_vector(),
                std::num::NonZeroU32::new(probe_k).expect("nonzero probe k"),
                Some(&scope),
            )
            .await
            .expect("real vector query");
        assert_eq!(
            u64::try_from(hits.len()).expect("hit count"),
            expected_embedded,
            "every eligible fixture node is queryable as a persisted row"
        );

        let after = graph_head_impl(&state, Some(scope))
            .await
            .expect("graph_head_impl after");
        assert!(after.node_count > 0, "ingest grew the node count");
        assert!(
            after.max_snapshot > before.max_snapshot,
            "ingest strictly advanced max_snapshot"
        );
    }

    /// Desktop ingest reads the server declarations from the settings.db the
    /// production startup opened: with rust's row removed, Rust code is refused
    /// naming rust before any write, and the IPC text carries the same refusal.
    ///
    /// Built through [`build_state_from`], never [`test_state`], because the
    /// wiring under test is the startup's; the route is authless and resolves
    /// without a request, so the only refusal left to reach is the server's.
    #[tokio::test]
    async fn desktop_ingest_with_the_rust_server_row_removed_refuses_naming_rust() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let mut cascade = Cascade::new();
        push_shipped_defaults(&mut cascade);
        cascade.push(Layer::defaults(ROUTE_WITHOUT_A_BATCH_BOUND).expect("valid route toml"));
        let state = build_state_from(cascade, Some(base))
            .await
            .expect("open through the production path");
        assert!(
            state
                .settings()
                .lsp_remove("rust")
                .await
                .expect("remove the rust row"),
            "startup seeds a rust server row, or removing it proves nothing"
        );

        let repo_dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            repo_dir.path().join("lib.rs"),
            "fn foo() -> i32 {\n    1\n}\n",
        )
        .expect("write fixture");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8");
        let error = ingest_start_impl(
            &state,
            IngestRequest {
                repo,
                artifact: ArtifactRef::new("github.com/hylla-io/desktop-no-server", "main")
                    .unwrap(),
                version: "0.0.1".into(),
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
            },
        )
        .await
        .expect_err("rust code with no declared server must refuse");
        let FeError::LanguageServerMissing(missing) = &error else {
            panic!("expected FeError::LanguageServerMissing, got {error:?}");
        };
        assert_eq!(missing.language, "rust");
        assert!(
            missing.expected.is_empty(),
            "a removed row leaves no candidate to try: {missing:?}"
        );
        let wire = to_wire_err(error);
        assert!(
            wire.contains("`rust`") && wire.contains("hylla lsp add rust"),
            "{wire}"
        );
        assert!(
            list_artifacts_impl(&state).await.expect("list").is_empty(),
            "a refused ingest wrote an artifact"
        );
    }

    /// A file Hylla cannot parse refuses the desktop ingest whole, and the IPC
    /// text names the file, its format and the ignore fix; the same call with
    /// the file ignored ingests.
    #[tokio::test]
    async fn desktop_ingest_of_an_unsupported_file_refuses_naming_it() {
        let (state, _storage, _dir) = state().await;
        let repo_dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(repo_dir.path().join("README.md"), "# Notes\n\nIntro.\n")
            .expect("write markdown");
        std::fs::write(repo_dir.path().join("solver.jl"), "solve(x) = x\n").expect("write jl");
        std::fs::write(repo_dir.path().join(".env"), "KEY=secret\n").expect("write env");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8");
        let request = |ignore: Vec<String>| IngestRequest {
            repo: repo.clone(),
            artifact: ArtifactRef::new("github.com/hylla-io/desktop-julia", "main").unwrap(),
            version: "0.0.1".into(),
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore,
        };
        let error = ingest_start_impl(&state, request(Vec::new()))
            .await
            .expect_err("a .jl file has no parse route");
        assert!(matches!(error, FeError::Unparseable(_)), "{error:?}");
        // The IPC error the form reads: the refusal as data, `.env` named.
        let body = error.wire_body();
        assert_eq!(body["unparseable"]["formats"][0]["format"], "jl", "{body}");
        assert_eq!(
            body["unparseable"]["not_read"]["groups"][0]["files"][0], ".env",
            "{body}"
        );
        let wire = body["error"].as_str().expect("message").to_owned();
        for part in ["solver.jl", ".jl", "Not supported", "*.jl", "`.env`"] {
            assert!(wire.contains(part), "{part:?} unnamed in {wire}");
        }
        assert!(
            list_artifacts_impl(&state).await.expect("list").is_empty(),
            "a refused ingest wrote an artifact"
        );

        let summary = ingest_start_impl(&state, request(vec!["*.jl".into()]))
            .await
            .expect("the same call with the file ignored ingests");
        assert_eq!(summary.files_ignored_by_call, 1);
        let not_read = serde_json::to_value(&summary.not_read).expect("serializes");
        assert_eq!(
            not_read["groups"][0]["reason"], "never_ingested",
            "{not_read}"
        );
        assert_eq!(summary.not_read.total(), 1, "{not_read}");
    }

    /// An open GDD edit session refuses the desktop ingest, and the IPC error
    /// the form reads carries the pipeline's typed object as data — the same
    /// fields the CLI, MCP and devserver hand back — while the edit stays open
    /// (DL-234).
    #[tokio::test]
    async fn desktop_ingest_over_an_open_edit_session_refuses_with_the_session_as_data() {
        use futures_util::StreamExt as _;
        let (state, storage, _dir) = state().await;
        let repo_dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(repo_dir.path().join("README.md"), "# Notes\n\nIntro.\n")
            .expect("write markdown");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8");
        let artifact =
            ArtifactRef::new("github.com/hylla-io/desktop-edit-session", "main").unwrap();
        let request = |version: &str| IngestRequest {
            repo: repo.clone(),
            artifact: artifact.clone(),
            version: version.into(),
            artifact_type: "code".into(),
            prompt_profile: "default".into(),
            ignore: Vec::new(),
        };
        ingest_start_impl(&state, request("0.0.1"))
            .await
            .expect("first ingest");

        let original = storage
            .nodes(hylla_model::NodeQuery {
                scope: Some(hylla_model::Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("node row"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .find(|n| n.core.locator.is_some())
            .expect("a located node to edit");
        let mut edited = original.clone();
        edited.core.content = Some("EDITED".into());
        storage
            .advance_working(hylla_storage::WorkingAdvance {
                node: edited,
                expected_snapshot: original.version.version_start,
                expected_region_hash: original.core.locator.clone().unwrap().region_hash,
            })
            .await
            .expect("open an edit session");

        let error = ingest_start_impl(&state, request("0.0.2"))
            .await
            .expect_err("an open edit session must refuse the ingest");
        let body = error.wire_body();
        assert_eq!(
            body["edit_session_open"],
            serde_json::json!({
                "artifact": {
                    "artifact_id": "github.com/hylla-io/desktop-edit-session",
                    "branch": "main",
                },
                "band": 1,
                "row_count": 2,
            }),
            "{body}"
        );
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|m| m.contains("has unsaved edits")),
            "{body}"
        );
        let head = storage
            .get_node(&hylla_model::Scope::Artifact(artifact), &original.core.id)
            .await
            .expect("the edited row is open");
        assert_eq!(head.core.content.as_deref(), Some("EDITED"));
    }

    /// The form's choices come from the same settings.db the ingest checks.
    #[tokio::test]
    async fn ingest_choices_offer_the_seeded_types_and_what_each_set_serves() {
        let (state, _storage, _dir) = state().await;
        let choices = ingest_choices_impl(&state).await.expect("choices");
        let types: Vec<&str> = choices
            .artifact_types
            .iter()
            .map(|t| t.name.as_str())
            .collect();
        assert_eq!(types, ["code", "docs", "ebook", "paper"]);
        let default = choices
            .prompt_sets
            .iter()
            .find(|s| s.name == "default")
            .expect("the shipped prompt set");
        assert!(default.serves.iter().any(|t| t == "code"), "{default:?}");
    }

    /// The IPC leg reaches the hosted runner and surfaces its typed refusal: an answer to a card
    /// the work graph does not hold is refused naming it, never accepted.
    #[tokio::test]
    async fn card_answer_command_refuses_an_unknown_card_by_name() {
        let (state, _storage, _dir) = state().await;
        let card_id = "hylla.work@main/card/no-such-card";
        let err = card_answer_impl(
            state.card_answer(),
            &WorkspaceRegistry::default(),
            CardAnswerRequest {
                card_id: card_id.to_owned(),
                question_id: "hylla.work@main/question/q".to_owned(),
                text: "yes".to_owned(),
                to: Some(vec!["orchestrator".to_owned()]),
                attachments: Vec::new(),
                decision: None,
                links: Vec::new(),
            },
        )
        .await
        .expect_err("no such card");
        assert!(err.contains("no card") && err.contains(card_id), "{err}");
    }

    /// A launch with no lagom declaration anywhere — no row, no file — answers a board card's
    /// question: the ceilings a run spawns under resolve from settings.db, the shipped
    /// definitions answering for an unchanged install.
    #[tokio::test]
    async fn a_launch_with_no_lagom_declaration_answers_a_board_question() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let state = build_state_from(explicit_cascade(""), Some(base))
            .await
            .expect("the launch needs no lagom declaration");
        assert!(
            state
                .settings()
                .lagom_policy("summary")
                .await
                .expect("read")
                .is_some(),
            "the shipped ceiling resolves with no row"
        );
        let (card_id, question_id) = seed_board_question(state.work(), "unconfigured").await;
        let outcome = card_answer_impl(
            state.card_answer(),
            &WorkspaceRegistry::default(),
            CardAnswerRequest {
                card_id,
                question_id,
                text: "yes".to_owned(),
                to: Some(vec!["orchestrator".to_owned()]),
                attachments: Vec::new(),
                decision: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("a board answer is taken");
        assert_eq!(outcome.run_id, None);
    }

    /// The app as launched writes each writer's id beside its name (DL-438
    /// item 5): a card made through the app's board and the person's answer
    /// through its answer runner each store the id that name keeps in
    /// settings.db, read straight from the rows through a handle that looks
    /// no id up. The app is where the person writes, so dropping the wiring
    /// at either open must turn this red.
    #[tokio::test]
    async fn the_launched_app_stores_each_writers_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let state = build_state_from(explicit_cascade(""), Some(base.clone()))
            .await
            .expect("launch");
        let (card_id, question_id) = seed_board_question(state.work(), "ids").await;
        let outcome = card_answer_impl(
            state.card_answer(),
            &WorkspaceRegistry::default(),
            CardAnswerRequest {
                card_id: card_id.clone(),
                question_id,
                text: "yes".to_owned(),
                to: Some(vec!["orchestrator".to_owned()]),
                attachments: Vec::new(),
                decision: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("answered");
        let kept = |name: &'static str| {
            let settings = state.settings().clone();
            async move {
                settings
                    .setting_get(&format!(
                        "{}{name}",
                        hylla_settings::BOARD_AUTHOR_KEY_PREFIX
                    ))
                    .await
                    .expect("read")
                    .unwrap_or_else(|| panic!("{name} keeps an id"))
                    .value["uuid"]
                    .as_str()
                    .expect("an id")
                    .to_owned()
            }
        };
        let cascade = explicit_cascade("");
        let dirs = resolve_data_dirs(&cascade, Some(base.as_path())).expect("dirs");
        let rows = WorkGraph::open(&dirs, &cascade).await.expect("work.db");
        let card = rows
            .node(&hylla_fe_api::parse_node_id(&card_id).expect("card id"))
            .await
            .expect("card");
        // "orchestrator" is a shipped older name of "orch": it writes under
        // the id "orch" keeps.
        assert_eq!(
            card.author.id(),
            Some(kept("orch").await.as_str()),
            "through the app's board"
        );
        let answer = rows
            .node(&hylla_fe_api::parse_node_id(&outcome.answer_id).expect("answer id"))
            .await
            .expect("answer");
        assert_eq!(
            (answer.author.as_str(), answer.author.id()),
            (DEVELOPER, Some(kept(DEVELOPER).await.as_str())),
            "through the app's answer runner"
        );
    }

    /// The IPC leg answers a board card's question as the developer, names no
    /// run, and refuses a second answer and an unknown question in plain text.
    #[tokio::test]
    async fn card_answer_command_answers_a_board_card_question() {
        let (state, _storage, dir) = state().await;
        let work = test_runner_work(dir.path()).await;
        let (card_id, question_id) = seed_board_question(&work, "desk").await;
        let request = |question_id: &str, text: &str| CardAnswerRequest {
            card_id: card_id.clone(),
            question_id: question_id.to_owned(),
            text: text.to_owned(),
            to: Some(vec!["orchestrator".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links: Vec::new(),
        };

        let none_open = WorkspaceRegistry::default();
        let outcome = card_answer_impl(
            state.card_answer(),
            &none_open,
            request(&question_id, "call it hylla"),
        )
        .await
        .expect("the board answer is accepted");
        assert_eq!(
            (&outcome.run_id, &outcome.step_key, &outcome.run_status),
            (&None, &None, &None)
        );
        let answer = work
            .node(&hylla_fe_api::parse_node_id(&outcome.answer_id).expect("answer id"))
            .await
            .expect("the answer node exists");
        assert_eq!(
            (answer.author.as_str(), answer.body.as_str()),
            (DEVELOPER, "call it hylla")
        );

        let err = card_answer_impl(
            state.card_answer(),
            &none_open,
            request(&question_id, "again"),
        )
        .await
        .expect_err("answered");
        assert!(err.contains("already answered"), "{err}");
        let err = card_answer_impl(
            state.card_answer(),
            &none_open,
            request("hylla.work@main/question/nope", "x"),
        )
        .await
        .expect_err("unknown question");
        assert!(err.contains("no question"), "{err}");
    }

    /// A file an answer links is a path the caller names, the phone's
    /// included: one outside the folders open in Hylla refuses the answer
    /// before anything is read or written, as an attached file does.
    #[tokio::test]
    async fn card_answer_command_refuses_a_link_outside_the_open_folders() {
        let (state, _storage, dir) = state().await;
        let work = test_runner_work(dir.path()).await;
        let (card_id, question_id) = seed_board_question(&work, "linked").await;
        let open = tempfile::tempdir().expect("open folder");
        let registry = WorkspaceRegistry::default();
        registry
            .authorize(open.path().canonicalize().expect("real"))
            .expect("open a folder");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let secret = elsewhere
            .path()
            .canonicalize()
            .expect("real")
            .join("id_rsa");
        std::fs::write(&secret, b"secret").expect("secret");
        let request = |links: Vec<hylla_fe_api::LinkRequest>| CardAnswerRequest {
            card_id: card_id.clone(),
            question_id: question_id.clone(),
            text: "see [this](./ref/r1)".to_owned(),
            to: Some(vec!["orchestrator".to_owned()]),
            attachments: Vec::new(),
            decision: None,
            links,
        };

        let refused = card_answer_impl(
            state.card_answer(),
            &registry,
            request(vec![hylla_fe_api::LinkRequest {
                key: "r1".to_owned(),
                target: hylla_fe_api::LinkRequestTarget::File {
                    path: secret.display().to_string(),
                    lines: None,
                    branch: None,
                },
            }]),
        )
        .await
        .expect_err("a linked file outside the open folders");
        assert_eq!(refused, "That file is outside the folders open in Hylla.");
        card_answer_impl(state.card_answer(), &registry, request(Vec::new()))
            .await
            .expect("nothing was written, so the question is still open");
    }

    /// A phone installed before `to` existed sends an answer naming no one;
    /// the command takes it, addressed as the reply box would address it.
    /// An explicit empty or unknown pick is still refused, writing nothing.
    #[tokio::test]
    async fn card_answer_command_takes_an_answer_that_names_no_one() {
        let (state, _storage, dir) = state().await;
        state
            .settings()
            .board_recipients_set(&hylla_settings::BoardRecipients {
                default: vec!["orchestrator".to_owned(), "planner".to_owned()],
            })
            .await
            .expect("recipients");
        let work = test_runner_work(dir.path()).await;
        let (card_id, question_id) = seed_board_question(&work, "old-phone").await;
        let none_open = WorkspaceRegistry::default();
        let decode = |v: serde_json::Value| -> CardAnswerRequest {
            serde_json::from_value(v).expect("the request decodes")
        };

        for (to, refused) in [
            (serde_json::json!([]), "Pick who gets this."),
            (
                serde_json::json!(["stranger"]),
                "No one here is called stranger. Pick from the list.",
            ),
        ] {
            let err = card_answer_impl(
                state.card_answer(),
                &none_open,
                decode(serde_json::json!({
                    "card_id": card_id, "question_id": question_id, "text": "no", "to": to,
                })),
            )
            .await
            .expect_err("an explicit pick is checked");
            assert_eq!(err, refused);
        }

        let outcome = card_answer_impl(
            state.card_answer(),
            &none_open,
            decode(serde_json::json!({
                "card_id": card_id, "question_id": question_id, "text": "from an old phone",
            })),
        )
        .await
        .expect("an answer naming no one is taken");
        let answer = work
            .node(&hylla_fe_api::parse_node_id(&outcome.answer_id).expect("answer id"))
            .await
            .expect("the answer node exists");
        assert_eq!(answer.body, "from an old phone");
        // Stored by the name it goes by now: the shipped alias makes
        // "orchestrator" mean "orch".
        assert_eq!(answer.to, ["orch", "planner"]);
    }

    /// A settings.db from a newer build is refused naming the file and both
    /// versions.
    #[test]
    fn a_newer_settings_db_refusal_names_the_file_and_both_versions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let err = StoreOpenError::at(
            &path,
            SettingsError::UnsupportedSchemaVersion {
                found: 20,
                supported: 18,
            },
        );
        let text = StartupError(Box::new(err)).to_string();
        assert!(
            text.contains(path.as_str())
                && text.contains("version 20")
                && text.contains("version 18")
                && text.contains("never migrates the file down or resets it"),
            "{text}"
        );
    }

    /// `enrichment_coverage_impl` on an empty scope never divides-by-zero and
    /// reports zeroed coverage, matching `FeApi::enrichment_coverage`.
    #[tokio::test]
    async fn enrichment_coverage_command_is_zero_for_an_empty_scope() {
        let (state, _storage, _dir) = state().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/coverage-fixture", "main").unwrap();

        let coverage = enrichment_coverage_impl(&state, artifact)
            .await
            .expect("enrichment_coverage_impl");
        assert_eq!(coverage.total_nodes, 0);
        assert_eq!(coverage.coverage_ratio, 0.0);
    }

    const LOCK_HOLD: std::time::Duration = std::time::Duration::from_millis(200);

    /// A raw second connection holding EXCLUSIVE on a current-schema file: a
    /// rival process in its commit phase. RESERVED would still admit the open's
    /// reads.
    async fn exclusive_holder(path: &Utf8Path) -> rusqlite::Connection {
        drop(
            SettingsDb::open(path)
                .await
                .expect("migrate the file current"),
        );
        let holder = rusqlite::Connection::open(path.as_std_path()).expect("open holder");
        holder
            .execute_batch("BEGIN EXCLUSIVE")
            .expect("take the exclusive lock");
        holder
    }

    /// Attempts spent when `err` is the launch refusal wrapping the typed
    /// contended-open variant; `None` for any other cause.
    fn contended_attempts(err: &(dyn std::error::Error + 'static)) -> Option<u32> {
        match err
            .downcast_ref::<StoreOpenError>()?
            .source
            .downcast_ref::<SettingsError>()?
        {
            SettingsError::OpenLockContended { attempts, .. } => Some(*attempts),
            _ => None,
        }
    }

    /// Bootstrap site: startup waits out a rival holding settings.db and reads
    /// its rows once released.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bootstrap_settings_open_waits_out_a_released_lock() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("root");
        let holder = exclusive_holder(&dirs.settings_db.path).await;
        let started = std::time::Instant::now();

        let (built, released) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(build_cascade_with_settings(Some(base.as_path())), async {
                tokio::time::sleep(LOCK_HOLD).await;
                holder.execute_batch("COMMIT")
            })
        })
        .await
        .expect("the contended open must not hang");
        released.expect("release");
        if let Err(err) = built {
            panic!("a lock released inside the budget must open: {err}");
        }
        assert!(
            started.elapsed() >= LOCK_HOLD,
            "the open never met the lock"
        );
    }

    /// Bootstrap site, lock never released: the typed contended error reaches
    /// the launch refusal, not a panic or a `Backend` error.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bootstrap_settings_open_refuses_typed_when_the_lock_outlasts_the_budget() {
        assert_hermetic_env_unset();
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&build_cascade(), Some(base.as_path())).expect("resolve");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("root");
        let _holder = exclusive_holder(&dirs.settings_db.path).await;

        let err = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            build_cascade_with_settings(Some(base.as_path())),
        )
        .await
        .expect("an exhausted budget must not hang")
        .expect_err("a never-released lock must refuse");
        assert!(
            contended_attempts(&*err).is_some(),
            "typed contended open, got {err}"
        );
        assert!(
            StartupError(err)
                .to_string()
                .contains(dirs.settings_db.path.as_str()),
            "the launch refusal names the file"
        );
    }

    /// Governing site: `build_state_from` waits out a released lock.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn state_settings_open_waits_out_a_released_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let dirs = resolve_data_dirs(&explicit_cascade(""), Some(base.as_path())).expect("resolve");
        // Corpus pre-created so the settings open, not corpus schema work,
        // spans the hold.
        drop(
            build_state_from(explicit_cascade(""), Some(base.clone()))
                .await
                .expect("first launch"),
        );
        let holder = exclusive_holder(&dirs.settings_db.path).await;
        let started = std::time::Instant::now();

        let (built, released) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(build_state_from(explicit_cascade(""), Some(base)), async {
                tokio::time::sleep(LOCK_HOLD).await;
                holder.execute_batch("COMMIT")
            })
        })
        .await
        .expect("the contended open must not hang");
        released.expect("release");
        if let Err(err) = built {
            panic!("a lock released inside the budget must open: {err}");
        }
        assert!(
            started.elapsed() >= LOCK_HOLD,
            "the open never met the lock"
        );
    }

    /// Governing site, lock never released: the refusal is typed and spent
    /// exactly the budget THIS cascade declares.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn state_settings_open_spends_the_declared_budget_then_refuses_typed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(dir.path().join("io.hylla.app")).expect("utf8");
        let budget =
            "[storage.write]\nmax_attempts = 3\nbase_backoff_ms = 5\nmax_backoff_ms = 10\n";
        let dirs =
            resolve_data_dirs(&explicit_cascade(budget), Some(base.as_path())).expect("resolve");
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("root");
        let _holder = exclusive_holder(&dirs.settings_db.path).await;

        let err = match tokio::time::timeout(
            std::time::Duration::from_secs(30),
            build_state_from(explicit_cascade(budget), Some(base)),
        )
        .await
        .expect("an exhausted budget must not hang")
        {
            Err(err) => err,
            Ok(_) => panic!("a never-released lock must refuse"),
        };
        assert_eq!(contended_attempts(&*err), Some(3), "got {err}");
        assert!(
            StartupError(err)
                .to_string()
                .contains(dirs.settings_db.path.as_str()),
            "the launch refusal names the file"
        );
    }
}
